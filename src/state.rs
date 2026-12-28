use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, BufReader, Cursor, Read as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;

use base64::Engine as _;
use chrono::{DateTime, Local};
use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::widget::image::Handle;
use iced::widget::{text_editor, text_input};
use iced::{Subscription, Task};
use tokio::sync::mpsc;

use crate::acp::{
    pick_auto_allow_option, worktree_worker_key, AcpCommand, AcpEvent, PromptImage, PromptPayload,
    PromptResource, MAIN_WORKER,
};
use crate::agy::{
    effort_label_pt, fetch_models, fetch_usage, find_agy_binary, launch_login, launch_logout,
    AgyModel, AgyModelFamily, AgyQuota,
};
use crate::lsp::{
    file_uri_to_path, find_lsp_binary, kind_for_path, language_id_for_path, path_to_file_uri,
    DiagSeverity, LspCommand, LspDiagnostic, LspEvent, LspKind, LspStatus,
};
use crate::mcp::{
    format_kv_lines, join_args, parse_kv_lines, split_args, validate_server, McpCapabilities,
    McpServerConfig, McpTransport,
};
use crate::model::{
    badge_for, format_diff_comments_prompt, human_size, parse_diff, read_entries, Artifact,
    ArtifactItem, ArtifactSection, AttachedImage, ChatAttachment, ChatMessage, ConvRuntime,
    Conversation, DiffComment, DiffFile, DiffKind, DiffLine, EditorTab, MentionItem, MentionTarget,
    Mode, Page, PanelTab, Project, Review, Role, SlashItem, Verification, WorkLog, WorkStep,
    SLASH_COMMANDS,
};
use crate::providers::{detect_installed_providers, AgentProvider, ProviderStatus};
use crate::pty::{PtyCommand, PtyEvent, TerminalBuffer};
use crate::scheduler::{is_due, minute_key, validate_task, ScheduledTask};
use crate::search::{build_visible_tree, search_files, search_text, FileMatch, TextMatch, TreeRow};
use crate::storage::{
    clamp_panel_width, default_state_path, load_state_from, save_state_to, PersistedConversation,
    PersistedMessage, PersistedProject, PersistedState, DEFAULT_PANEL_WIDTH,
};
use crate::theme::ThemeMode;
use crate::worktree::{create_worktree, merge_worktree, remove_worktree, WorktreeInfo};

pub const LOGO_BYTES: &[u8] = include_bytes!("../tucano-logo-laranja-quadrado.png");

pub fn sidebar_search_input_id() -> text_input::Id {
    text_input::Id::new("sidebar-search-input")
}

pub fn sidebar_rename_input_id() -> text_input::Id {
    text_input::Id::new("sidebar-rename-input")
}

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSegment<'a> {
    Text(&'a str),
    Command(&'a str),
}

pub fn parse_slash_segments(input: &str) -> Vec<PromptSegment<'_>> {
    let mut segments = Vec::new();
    let mut text_start = 0usize;
    let bytes = input.as_bytes();
    let mut idx = 0usize;

    while idx < input.len() {
        let Some(ch) = input[idx..].chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();

        if ch == '/' {
            let preceded_by_ws = idx == 0
                || input[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace);

            if preceded_by_ws {
                let after_slash = idx + 1;
                if after_slash < bytes.len() && bytes[after_slash].is_ascii_alphabetic() {
                    let mut end = after_slash + 1;
                    while end < bytes.len()
                        && (bytes[end].is_ascii_alphanumeric()
                            || bytes[end] == b'-'
                            || bytes[end] == b'_')
                    {
                        end += 1;
                    }
                    let next_ch = input[end..].chars().next();
                    let valid_boundary = match next_ch {
                        None => true,
                        Some(c) if c.is_whitespace() => true,
                        Some(',' | '.' | ';' | ':' | '!' | '?' | ')' | ']') => true,
                        _ => false,
                    };
                    if valid_boundary {
                        if text_start < idx {
                            segments.push(PromptSegment::Text(&input[text_start..idx]));
                        }
                        segments.push(PromptSegment::Command(&input[idx..end]));
                        text_start = end;
                        idx = end;
                        continue;
                    }
                }
            }
        }

        idx += ch_len;
    }

    if text_start < input.len() {
        segments.push(PromptSegment::Text(&input[text_start..]));
    }

    segments
}

pub fn prompt_preceding_message(messages: &[ChatMessage], agent_msg_id: usize) -> Option<String> {
    let pos = messages.iter().position(|m| m.id == agent_msg_id)?;
    messages[..pos]
        .iter()
        .rev()
        .find(|m| m.role == Role::User && !m.text.trim().is_empty())
        .map(|m| m.text.clone())
}

pub fn preview_queued_prompt(prompt: &str) -> String {
    let collapsed: String = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX_CHARS: usize = 64;
    if collapsed.chars().count() > MAX_CHARS {
        let head: String = collapsed.chars().take(MAX_CHARS).collect();
        format!("{}...", head)
    } else {
        collapsed
    }
}

pub fn format_msg_timestamp(created: DateTime<Local>, now: DateTime<Local>) -> String {
    if created.date_naive() == now.date_naive() {
        created.format("%H:%M").to_string()
    } else {
        created.format("%d/%m %H:%M").to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitSummary {
    pub hash: String,
    pub subject: String,
    pub relative_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalTab {
    pub id: usize,
    pub title: String,
    pub cwd: PathBuf,
    pub pty_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomizationScope {
    Project,
    Global,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomizationFilter {
    All,
    Project,
    Global,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomizationKind {
    Skill,
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomizationItem {
    pub name: String,
    pub label: String,
    pub description: Option<String>,
    pub scope: CustomizationScope,
    pub kind: CustomizationKind,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub enum Message {
    ToggleTheme,
    ToggleSidebar,
    TogglePanel,
    PanelSplitterHover(bool),
    PanelResizeStart,
    PanelResizeMove(f32),
    PanelResizeEnd,
    ToggleOverview,
    ToggleSearch,
    SetPage(Page),
    SelectTab(PanelTab),

    NavBack,
    NavForward,

    ToggleProject(usize),
    SelectProject(usize),
    AddProjectDialog,

    SelectConversation(usize),
    NewConversation,
    ForkConversation,
    DeleteConversation(usize),
    SearchChanged(String),
    // Sidebar UX
    ClearSearch,
    TogglePinConversation(usize),
    StartRenameConversation(usize),
    RenameConversationInputChanged(String),
    CommitRenameConversation,
    CancelRenameConversation,
    RequestDeleteConversation(usize),
    CancelDeleteConversation,
    ActivityPulseTick,

    // Track B — Git Worktrees
    CreateWorktreeConversation(usize, Option<String>),
    WorktreeCreated(usize, Result<WorktreeInfo, String>),
    MergeActiveWorktree,
    WorktreeMerged(usize, Result<String, String>),
    RemoveActiveWorktree,
    WorktreeRemoved(usize, Result<(), String>),

    // Track A — Rich Composer
    ComposerChanged(String),
    AttachFileToComposer,
    AttachImageFile,
    PasteImageFromClipboard,
    RemoveComposerImage(usize),
    RemoveComposerMention(usize),
    SelectMentionItem(usize),
    SelectSlashItem(usize),
    ToggleMode,
    SendPrompt,
    CancelTurn,
    ResendPromptForMessage(usize),
    RemoveQueuedPrompt(usize),
    ClearQueuedPrompts,
    DispatchNextQueuedPrompt,
    QuickAction(QuickKind),

    // Popup keyboard navigation
    PopupUp,
    PopupDown,
    PopupAccept,
    PopupEscape,

    // Official Antigravity CLI / ACP integration
    Acp(AcpEvent),
    RespondPermission(u64, Option<String>),
    ModelsLoaded(Result<Vec<AgyModelFamily>, String>),
    UsageLoaded(Result<Vec<AgyQuota>, String>),
    RefreshAgy,
    ToggleModelPicker,
    ModelSearchChanged(String),
    SelectModelFamily(usize),
    SelectEffort(String),
    AgyLogin,
    AgyLogout,

    ToggleWorkLog(usize),
    OpenArtifact(usize),
    OpenLink(String),
    OpenFileInBrowser(PathBuf),
    CopyText(usize, String),

    OpenFile(PathBuf),
    RefreshFiles,

    // Multi-tab Editor, File Tree, Text Search & Quick Open
    EditorAction(usize, text_editor::Action),
    SelectEditorTab(usize),
    CloseEditorTab(usize),
    ConfirmCloseEditorTab(usize),
    CancelCloseEditorTab,
    SaveActiveEditorTab,
    SendSelectionToChat,
    ToggleTreeDir(PathBuf),
    ToggleTextSearch,
    TextSearchChanged(String),
    TextSearchLoaded(u64, Vec<TextMatch>),
    OpenSearchMatch(PathBuf, usize),
    ToggleQuickOpen,
    QuickOpenQueryChanged(String),
    QuickOpenLoaded(u64, Vec<FileMatch>),
    QuickOpenSelect(PathBuf),
    QuickOpenPreviewHighlight(usize),
    QuickOpenPreviewAction(text_editor::Action),
    CloseQuickOpen,

    PageScanLoaded {
        root: PathBuf,
        workflows: Vec<(String, PathBuf)>,
        docs: Vec<CustomizationItem>,
        lsp_detected: Vec<(LspKind, bool)>,
    },
    Noop,

    // Track A — Actionable Diff Review
    RefreshReview,
    ReviewLoaded(usize, Review),
    OpenDiffComment {
        file: String,
        line: Option<u32>,
        snippet: String,
    },
    DiffCommentDraftChanged(String),
    SaveDiffComment,
    CancelDiffComment,
    DeleteDiffComment(usize),
    SendDiffCommentsToAgent,
    GitStageFile(String),
    GitUnstageFile(String),
    GitAskDiscardFile(String),
    GitConfirmDiscardFile(String, bool),
    GitCancelDiscard,
    CommitMessageChanged(String),
    GitCommit,
    GitActionFinished(usize, Result<String, String>),

    // Track C — ConPTY Terminal
    Pty(PtyEvent),
    TermInputChanged(String),
    RunTermCommand,
    PtySendCtrlC,
    PtyRestart,
    ClearTerminal,
    NewTerminalTab,
    SelectTerminalTab(usize),
    CloseTerminalTab(usize),

    // Track C — LSP Diagnostics & Code Intelligence
    Lsp(LspEvent),
    LspRequestDefinition,
    LspRequestHover,
    LspRequestCompletion,
    LspAcceptCompletion(usize),
    LspDismissPopups,
    LspOpenRename,
    LspRenameInputChanged(String),
    LspSubmitRename,
    // Live remote control bridge (used by tucano-mcp)
    Control(crate::control::ControlEvent),

    // Scheduled Tasks (Cron)
    SchedulerTick,
    OpenNewCronForm,
    CancelCronForm,
    CronNameChanged(String),
    CronExprChanged(String),
    CronPromptChanged(String),
    CronPresetSelected(String),
    CronSave,
    ToggleScheduledTask(usize),
    DeleteScheduledTask(usize),
    RunScheduledTaskNow(usize),

    // Multi-provider BYOS
    SelectProvider(AgentProvider),
    RefreshProviders,

    ToggleLspEnabled,
    ToggleEditorProblems,
    FixDiagnosticWithAgent(PathBuf, LspDiagnostic),

    // MCP Servers
    OpenNewMcpForm,
    EditMcpServer(usize),
    CancelMcpForm,
    McpNameChanged(String),
    McpTransportChanged(bool),
    McpCommandChanged(String),
    McpArgsChanged(String),
    McpUrlChanged(String),
    McpKvChanged(String),
    SaveMcpServer,
    ToggleMcpServer(usize),
    DeleteMcpServer(usize),

    BrowserUrlChanged(String),
    OpenExternalUrl,
    CaptureBrowserPreview,
    BrowserPreviewLoaded(Result<crate::browser::BrowserCapture, String>),
    AttachBrowserPreviewToChat,
    SelectBrowserHistory(String),
    // Customizations / Skills manager
    ToggleSkillForm,
    SkillNameChanged(String),
    SkillDescChanged(String),
    CreateSkillFile,
    CreateAgentsMdFile,
    UseCustomizationInChat(String),
    SetCustomizationFilter(CustomizationFilter),
    CustomizationSearchChanged(String),
    // Git history in Review tab
    ToggleGitHistory,
    GitHistoryLoaded(Vec<GitCommitSummary>),
    InspectGitCommit(String),
    GitCommitDiffLoaded(String, Result<String, String>),
    CloseGitCommitDiff,
}

#[derive(Debug, Clone, Copy)]
pub enum QuickKind {
    ScanWorkspace,
    CheckGit,
    OpenTerminal,
}

pub struct TucanoApp {
    pub theme_mode: ThemeMode,
    pub logo_handle: Handle,
    pub sidebar_open: bool,
    pub panel_open: bool,
    pub panel_width: f32,
    pub panel_dragging: bool,
    pub panel_splitter_hovered: bool,
    panel_cursor_x: Option<f32>,
    panel_drag_start_x: Option<f32>,
    panel_drag_start_width: f32,
    pub overview_open: bool,
    pub search_open: bool,
    pub page: Page,
    pub panel_tab: PanelTab,

    pub projects: Vec<Project>,
    pub active_project_id: usize,
    pub conversations: Vec<Conversation>,
    pub active_conversation_id: usize,
    pub nav_history: Vec<usize>,
    pub nav_index: usize,

    pub search_query: String,
    // Sidebar UX
    pub renaming_conversation_id: Option<usize>,
    pub rename_conversation_input: String,
    pub confirm_delete_conversation: Option<usize>,
    pub activity_pulse_phase: u8,
    pub composer_input: String,
    pub composer_images: Vec<AttachedImage>,
    pub composer_mentions: Vec<MentionTarget>,
    pub composer_notice: Option<String>,
    pub mention_menu_open: bool,
    pub mention_results: Vec<MentionItem>,
    pub mention_selected: usize,
    pub slash_menu_open: bool,
    pub slash_results: Vec<SlashItem>,
    pub slash_selected: usize,
    pub mode: Mode,

    // Multi-worker persistent ACP state (mirrors Orca + parallel worktrees)
    pub acp_tx: Option<mpsc::UnboundedSender<AcpCommand>>,
    pub acp_connected: bool,
    pub acp_reconnecting: Option<u32>,
    pub acp_supports_image: bool,
    pub acp_supports_embedded_context: bool,
    loaded_sessions: HashSet<(String, String)>,
    preferred_family_name: Option<String>,
    preferred_effort: Option<String>,
    pub agy_available: bool,
    pub agy_families: Vec<AgyModelFamily>,
    pub agy_selected_family: usize,
    pub agy_selected_effort: String,
    pub agy_quotas: Vec<AgyQuota>,
    pub agy_tier: Option<String>,
    pub agy_loading_models: bool,
    pub agy_loading_usage: bool,
    pub agy_status_error: Option<String>,
    pub agy_usage_error: Option<String>,
    pub model_picker_open: bool,
    pub model_search: String,

    // Per-conversation runtime state for real parallel execution
    pub runtimes: HashMap<usize, ConvRuntime>,
    pub worktree_notice: Option<String>,

    pub current_dir: PathBuf,
    pub expanded_dirs: HashSet<PathBuf>,
    pub tree_rows: Vec<TreeRow>,
    pub editor_tabs: Vec<EditorTab>,
    pub active_editor_tab: Option<usize>,
    pub confirm_close_tab: Option<usize>,
    pub editor_notice: Option<String>,
    pub editor_problems_open: bool,
    pub text_search_open: bool,
    pub text_search_query: String,
    pub text_search_results: Vec<TextMatch>,
    text_search_gen: u64,

    // Quick Open with side preview
    pub quick_open: bool,
    pub quick_open_query: String,
    pub quick_open_results: Vec<FileMatch>,
    pub quick_open_index: usize,
    pub quick_open_preview_path: Option<PathBuf>,
    pub quick_open_preview_content: text_editor::Content,
    pub quick_open_preview_note: Option<String>,
    quick_open_gen: u64,

    pub cached_workflow_files: Vec<(String, PathBuf)>,
    pub cached_customization_docs: Vec<CustomizationItem>,
    pub cached_lsp_detected: Vec<(LspKind, bool)>,

    // Actionable Git review
    pub review: Review,
    pub diff_comments: Vec<DiffComment>,
    pub active_comment_target: Option<(String, Option<u32>, String)>,
    pub active_comment_draft: String,
    pub commit_message: String,
    pub git_action_notice: Option<String>,
    pub confirm_discard_file: Option<(String, bool)>,

    // ConPTY terminal
    pub pty_tx: Option<mpsc::UnboundedSender<PtyCommand>>,
    pub pty_buffers: HashMap<String, TerminalBuffer>,
    pub pty_spawned: HashSet<String>,
    pty_active_gen: HashMap<String, u64>,
    pub terminal_tabs: Vec<TerminalTab>,
    pub active_terminal_tab: HashMap<PathBuf, usize>,
    pub pty_notice: Option<String>,
    pub term_input: String,

    // LSP client
    pub lsp_enabled: bool,
    pub lsp_tx: Option<mpsc::UnboundedSender<LspCommand>>,
    pub lsp_statuses: HashMap<(LspKind, PathBuf), LspStatus>,
    pub lsp_diagnostics: HashMap<PathBuf, Vec<LspDiagnostic>>,
    pub lsp_hover_text: Option<String>,
    pub lsp_completions: Vec<crate::lsp::LspCompletionItem>,
    pub lsp_completion_selected: usize,
    pub lsp_rename_open: bool,
    pub lsp_rename_input: String,

    // MCP servers (ACP)
    pub mcp_servers: Vec<McpServerConfig>,
    pub acp_mcp_capabilities: McpCapabilities,
    pub mcp_form_open: bool,
    pub mcp_editing_id: Option<usize>,
    pub mcp_name_input: String,
    pub mcp_transport_is_http: bool,
    pub mcp_command_input: String,
    pub mcp_args_input: String,
    pub mcp_url_input: String,
    pub mcp_kv_input: String,
    pub mcp_error: Option<String>,

    // Scheduled Tasks (Cron)
    pub scheduled_tasks: Vec<ScheduledTask>,
    pub cron_form_open: bool,
    pub cron_name_input: String,
    pub cron_expr_input: String,
    pub cron_prompt_input: String,
    pub cron_error: Option<String>,

    // Multi-provider BYOS
    pub active_provider: AgentProvider,
    pub detected_providers: Vec<ProviderStatus>,

    pub browser_url: String,
    pub browser_loading: bool,
    pub browser_preview_handle: Option<Handle>,
    pub browser_preview_png: Option<Vec<u8>>,
    pub browser_preview_url: Option<String>,
    pub browser_history: Vec<String>,
    pub browser_error: Option<String>,
    // Skills / Customizations manager
    pub skill_form_open: bool,
    pub skill_name_input: String,
    pub skill_desc_input: String,
    pub skill_notice: Option<String>,
    pub customization_filter: CustomizationFilter,
    pub customization_search: String,
    // Git commit history in Review
    pub git_history_open: bool,
    pub git_history: Vec<GitCommitSummary>,
    pub git_commit_diff: Option<(String, String)>,
    pub copied_msg_id: Option<usize>,

    state_path: PathBuf,
    next_id: usize,
}

impl TucanoApp {
    pub fn new() -> (Self, Task<Message>) {
        Self::from_state_path(default_state_path())
    }

    fn from_state_path(state_path: PathBuf) -> (Self, Task<Message>) {
        let mut theme_mode = ThemeMode::Dark;
        let mut mode = Mode::Auto;
        let mut preferred_family_name: Option<String> = None;
        let mut preferred_effort: Option<String> = None;
        let mut lsp_enabled = true;
        let mut panel_width = DEFAULT_PANEL_WIDTH;
        let mut mcp_servers: Vec<McpServerConfig> = Vec::new();
        let mut scheduled_tasks: Vec<ScheduledTask> = Vec::new();
        let mut projects: Vec<Project> = Vec::new();
        let mut active_project_id: usize = 1;
        let mut conversations: Vec<Conversation> = Vec::new();
        let mut active_conversation_id: usize = 1;
        let mut next_id: usize = 10;

        if let Some(saved) = load_or_backup_state(&state_path) {
            lsp_enabled = saved.lsp_enabled;
            panel_width = clamp_panel_width(saved.panel_width);
            mcp_servers = saved.mcp_servers;
            scheduled_tasks = saved.scheduled_tasks;
            let loaded_projects: Vec<Project> = saved
                .projects
                .into_iter()
                .map(|p| Project {
                    id: p.id,
                    name: p.name,
                    path: PathBuf::from(&p.path),
                    expanded: p.expanded,
                })
                .collect();

            if !loaded_projects.is_empty() {
                theme_mode = if saved.theme_mode.eq_ignore_ascii_case("light") {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                mode = Mode::from_acp_id(&saved.mode);
                preferred_family_name = saved.selected_family_name;
                preferred_effort = saved.selected_effort;

                let loaded_proj_ids: HashSet<usize> = loaded_projects.iter().map(|p| p.id).collect();
                active_project_id = if loaded_proj_ids.contains(&saved.active_project_id) {
                    saved.active_project_id
                } else {
                    loaded_projects[0].id
                };

                let mut max_id = loaded_projects.iter().map(|p| p.id).max().unwrap_or(1);
                let mut msg_id_cursor = 1usize;

                let mut restored_convs: Vec<Conversation> = saved
                    .conversations
                    .into_iter()
                    .filter(|c| loaded_proj_ids.contains(&c.project_id))
                    .map(|c| {
                        max_id = max_id.max(c.id);
                        let created = parse_rfc3339_local(&c.created);
                        let wt_path = c.worktree_path.map(PathBuf::from);
                        let wt_branch = c.worktree_branch;
                        let messages = c
                            .messages
                            .into_iter()
                            .map(|m| {
                                let mid = msg_id_cursor;
                                msg_id_cursor += 1;
                                ChatMessage {
                                    id: mid,
                                    role: if m.role == "user" {
                                        Role::User
                                    } else {
                                        Role::Agent
                                    },
                                    mode: Mode::from_acp_id(&m.mode),
                                    text: m.text,
                                    attachments: Vec::new(),
                                    work: None,
                                    artifact_id: None,
                                    created: parse_rfc3339_local(&m.created),
                                    streaming: false,
                                }
                            })
                            .collect();
                        Conversation {
                            id: c.id,
                            project_id: c.project_id,
                            agy_conversation_id: c.agy_conversation_id,
                            worktree_path: wt_path,
                            worktree_branch: wt_branch,
                            title: c.title,
                            created,
                            updated_at: c.updated_at,
                            pinned: c.pinned,
                            messages,
                            artifacts: Vec::new(),
                            active_artifact: None,
                        }
                    })
                    .collect();

                if restored_convs.is_empty() {
                    max_id += 1;
                    let now = Local::now();
                    restored_convs.push(Conversation {
                        id: max_id,
                        project_id: active_project_id,
                        agy_conversation_id: None,
                        worktree_path: None,
                        worktree_branch: None,
                        title: "Nova conversa".into(),
                        created: now,
                        updated_at: Some(now.timestamp()),
                        pinned: false,
                        messages: Vec::new(),
                        artifacts: Vec::new(),
                        active_artifact: None,
                    });
                }

                active_conversation_id = if restored_convs
                    .iter()
                    .any(|c| c.id == saved.active_conversation_id)
                {
                    saved.active_conversation_id
                } else {
                    restored_convs[0].id
                };

                if let Some(conv) = restored_convs.iter().find(|c| c.id == active_conversation_id) {
                    active_project_id = conv.project_id;
                }

                let base_msg_id = max_id + 1;
                let mut offset = 0usize;
                for conv in &mut restored_convs {
                    for msg in &mut conv.messages {
                        msg.id = base_msg_id + offset;
                        offset += 1;
                    }
                }
                next_id = base_msg_id + offset + 10;
                if let Some(max_mcp_id) = mcp_servers.iter().map(|s| s.id).max() {
                    next_id = next_id.max(max_mcp_id + 1);
                }
                if let Some(max_cron_id) = scheduled_tasks.iter().map(|t| t.id).max() {
                    next_id = next_id.max(max_cron_id + 1);
                }

                projects = loaded_projects;
                conversations = restored_convs;
            }
        }

        if projects.is_empty() {
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let proj_name = cwd
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Workspace")
                .to_string();

            projects.push(Project {
                id: 1,
                name: proj_name,
                path: cwd,
                expanded: true,
            });
            active_project_id = 1;
            let now = Local::now();
            conversations.push(Conversation {
                id: 1,
                project_id: 1,
                agy_conversation_id: None,
                worktree_path: None,
                worktree_branch: None,
                title: "Nova conversa".into(),
                created: now,
                updated_at: Some(now.timestamp()),
                pinned: false,
                messages: Vec::new(),
                artifacts: Vec::new(),
                active_artifact: None,
            });
            active_conversation_id = 1;
            next_id = 10;
        }

        let active_cwd = conversations
            .iter()
            .find(|c| c.id == active_conversation_id)
            .and_then(|c| c.worktree_path.clone())
            .filter(|p| p.is_dir())
            .or_else(|| {
                projects
                    .iter()
                    .find(|p| p.id == active_project_id)
                    .map(|p| p.path.clone())
                    .filter(|p| p.is_dir())
            })
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        let expanded_dirs = HashSet::new();
        let tree_rows = build_visible_tree(&active_cwd, &expanded_dirs, 500);
        let agy_available = find_agy_binary().is_some();
        let (cached_workflow_files, cached_customization_docs, cached_lsp_detected) =
            scan_page_assets_with_home(&active_cwd, None);

        let app = Self {
            theme_mode,
            logo_handle: Handle::from_bytes(LOGO_BYTES),
            sidebar_open: true,
            panel_open: true,
            panel_width,
            panel_dragging: false,
            panel_splitter_hovered: false,
            panel_cursor_x: None,
            panel_drag_start_x: None,
            panel_drag_start_width: panel_width,
            overview_open: false,
            search_open: false,
            page: Page::Conversation,
            panel_tab: PanelTab::Files,
            projects,
            active_project_id,
            conversations,
            active_conversation_id,
            nav_history: vec![active_conversation_id],
            nav_index: 0,
            search_query: String::new(),
            renaming_conversation_id: None,
            rename_conversation_input: String::new(),
            confirm_delete_conversation: None,
            activity_pulse_phase: 0,
            composer_input: String::new(),
            composer_images: Vec::new(),
            composer_mentions: Vec::new(),
            composer_notice: None,
            mention_menu_open: false,
            mention_results: Vec::new(),
            mention_selected: 0,
            slash_menu_open: false,
            slash_results: Vec::new(),
            slash_selected: 0,
            mode,
            acp_tx: None,
            acp_connected: false,
            acp_reconnecting: None,
            acp_supports_image: false,
            acp_supports_embedded_context: false,
            loaded_sessions: HashSet::new(),
            preferred_family_name,
            preferred_effort,
            agy_available,
            agy_families: Vec::new(),
            agy_selected_family: 0,
            agy_selected_effort: "High".into(),
            agy_quotas: Vec::new(),
            agy_tier: None,
            agy_loading_models: agy_available,
            agy_loading_usage: agy_available,
            agy_status_error: if agy_available {
                None
            } else {
                Some("CLI oficial `agy` não encontrada.".into())
            },
            agy_usage_error: None,
            model_picker_open: false,
            model_search: String::new(),
            runtimes: HashMap::new(),
            worktree_notice: None,
            current_dir: active_cwd.clone(),
            expanded_dirs,
            tree_rows,
            editor_tabs: Vec::new(),
            active_editor_tab: None,
            confirm_close_tab: None,
            editor_notice: None,
            editor_problems_open: false,
            text_search_open: false,
            text_search_query: String::new(),
            text_search_results: Vec::new(),
            text_search_gen: 0,
            quick_open: false,
            quick_open_query: String::new(),
            quick_open_results: Vec::new(),
            quick_open_index: 0,
            quick_open_preview_path: None,
            quick_open_preview_content: text_editor::Content::new(),
            quick_open_preview_note: None,
            quick_open_gen: 0,
            cached_workflow_files,
            cached_customization_docs,
            cached_lsp_detected,
            review: Review::Loading,
            diff_comments: Vec::new(),
            active_comment_target: None,
            active_comment_draft: String::new(),
            commit_message: String::new(),
            git_action_notice: None,
            confirm_discard_file: None,
            pty_tx: None,
            pty_buffers: HashMap::new(),
            pty_spawned: HashSet::new(),
            pty_active_gen: HashMap::new(),
            terminal_tabs: Vec::new(),
            active_terminal_tab: HashMap::new(),
            pty_notice: None,
            term_input: String::new(),
            lsp_enabled,
            lsp_tx: None,
            lsp_statuses: HashMap::new(),
            lsp_diagnostics: HashMap::new(),
            lsp_hover_text: None,
            lsp_completions: Vec::new(),
            lsp_completion_selected: 0,
            lsp_rename_open: false,
            lsp_rename_input: String::new(),
            mcp_servers,
            acp_mcp_capabilities: McpCapabilities::default(),
            mcp_form_open: false,
            mcp_editing_id: None,
            mcp_name_input: String::new(),
            mcp_transport_is_http: false,
            mcp_command_input: String::new(),
            mcp_args_input: String::new(),
            mcp_url_input: String::new(),
            mcp_kv_input: String::new(),
            mcp_error: None,
            scheduled_tasks,
            cron_form_open: false,
            cron_name_input: String::new(),
            cron_expr_input: "0 9 * * 1-5".into(),
            cron_prompt_input: String::new(),
            cron_error: None,
            active_provider: AgentProvider::Antigravity,
            detected_providers: detect_installed_providers(),
            browser_url: "https://antigravity.google".into(),
            browser_loading: false,
            browser_preview_handle: None,
            browser_preview_png: None,
            browser_preview_url: None,
            browser_history: Vec::new(),
            browser_error: None,
            skill_form_open: false,
            skill_name_input: String::new(),
            skill_desc_input: String::new(),
            skill_notice: None,
            customization_filter: CustomizationFilter::All,
            customization_search: String::new(),
            git_history_open: false,
            git_history: Vec::new(),
            git_commit_diff: None,
            copied_msg_id: None,
            state_path,
            next_id,
        };

        let task = Task::batch([
            load_git_review_task(active_conversation_id, active_cwd),
            fetch_models_task(),
            fetch_usage_task(),
            app.trigger_page_scan(),
        ]);
        (app, task)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let pulse = if self.has_any_running_conv() {
            iced::time::every(std::time::Duration::from_millis(450))
                .map(|_| Message::ActivityPulseTick)
        } else {
            Subscription::none()
        };
        let mut subs = vec![
            crate::acp::subscription().map(Message::Acp),
            crate::pty::subscription().map(Message::Pty),
            crate::lsp::subscription().map(Message::Lsp),
            crate::control::subscription().map(Message::Control),
            iced::time::every(std::time::Duration::from_secs(30)).map(|_| Message::SchedulerTick),
            pulse,
            keyboard::on_key_press(handle_shortcut),
        ];
        if self.panel_dragging || self.panel_splitter_hovered {
            subs.push(iced::event::listen_with(handle_panel_drag_event));
        }
        Subscription::batch(subs)
    }

    pub fn shows_artifact_pane(&self) -> bool {
        self.panel_open && matches!(self.page, Page::Conversation)
    }

    fn cancel_panel_drag(&mut self) {
        self.panel_dragging = false;
        self.panel_splitter_hovered = false;
        self.panel_drag_start_x = None;
    }

    pub fn active_project(&self) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == self.active_project_id)
    }

    pub fn active_conversation(&self) -> Option<&Conversation> {
        self.conversations
            .iter()
            .find(|c| c.id == self.active_conversation_id)
    }

    fn active_conversation_mut(&mut self) -> Option<&mut Conversation> {
        let id = self.active_conversation_id;
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    pub fn active_cwd(&self) -> PathBuf {
        self.cwd_for_conv(self.active_conversation_id)
    }

    fn cwd_for_conv(&self, conv_id: usize) -> PathBuf {
        self.conversations
            .iter()
            .find(|c| c.id == conv_id)
            .and_then(|c| {
                c.worktree_path
                    .clone()
                    .filter(|p| p.is_dir())
                    .or_else(|| {
                        self.projects
                            .iter()
                            .find(|p| p.id == c.project_id)
                            .map(|p| p.path.clone())
                            .filter(|p| p.is_dir())
                    })
            })
            .or_else(|| {
                self.active_project()
                    .map(|p| p.path.clone())
                    .filter(|p| p.is_dir())
            })
            .unwrap_or_else(|| self.current_dir.clone())
    }

    pub fn active_pty_key(&self) -> String {
        let cwd = self.active_cwd();
        if let Some(&tab_id) = self.active_terminal_tab.get(&cwd) {
            if let Some(tab) = self.terminal_tabs.iter().find(|t| t.id == tab_id && t.cwd == cwd) {
                return tab.pty_key.clone();
            }
        }
        if let Some(tab) = self.terminal_tabs.iter().find(|t| t.cwd == cwd) {
            return tab.pty_key.clone();
        }
        cwd.to_string_lossy().into_owned()
    }

    pub fn terminal_tabs_for_active_cwd(&self) -> Vec<&TerminalTab> {
        let cwd = self.active_cwd();
        self.terminal_tabs.iter().filter(|t| t.cwd == cwd).collect()
    }

    fn ensure_default_terminal_tab(&mut self) -> String {
        let cwd = self.active_cwd();
        if !self.terminal_tabs.iter().any(|t| t.cwd == cwd) {
            let id = self.alloc_id();
            let pty_key = cwd.to_string_lossy().into_owned();
            self.terminal_tabs.push(TerminalTab {
                id,
                title: "Terminal 1".into(),
                cwd: cwd.clone(),
                pty_key: pty_key.clone(),
            });
            self.active_terminal_tab.insert(cwd, id);
            return pty_key;
        }
        self.active_pty_key()
    }

    pub fn worker_key_for_conv(&self, conv_id: usize) -> String {
        let is_wt = self
            .conversations
            .iter()
            .find(|c| c.id == conv_id)
            .is_some_and(|c| c.worktree_path.is_some());
        if is_wt {
            worktree_worker_key(conv_id)
        } else {
            MAIN_WORKER.into()
        }
    }

    pub fn conv_runtime(&self, conv_id: usize) -> Option<&ConvRuntime> {
        self.runtimes.get(&conv_id)
    }

    pub fn active_runtime(&self) -> Option<&ConvRuntime> {
        self.runtimes.get(&self.active_conversation_id)
    }

    pub fn is_active_running(&self) -> bool {
        self.active_runtime().is_some_and(|r| r.running)
    }

    pub fn is_conv_running(&self, conv_id: usize) -> bool {
        self.conv_runtime(conv_id).is_some_and(|r| r.running)
            || self
                .conversations
                .iter()
                .find(|c| c.id == conv_id)
                .is_some_and(|c| c.messages.iter().any(|m| m.streaming))
    }

    pub fn has_any_running_conv(&self) -> bool {
        self.runtimes.values().any(|r| r.running)
            || self
                .conversations
                .iter()
                .any(|c| c.messages.iter().any(|m| m.streaming))
    }

    pub fn filtered_conversations_for_project(&self, project_id: usize) -> Vec<&Conversation> {
        let q = self.search_query.trim().to_lowercase();
        let mut items: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| c.project_id == project_id)
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(&q))
            .collect();
        items.sort_by(|a, b| b.pinned.cmp(&a.pinned));
        items
    }

    pub fn active_context(&self) -> (u64, u64) {
        self.active_runtime()
            .map(|r| (r.context_used, r.context_size))
            .unwrap_or((0, 0))
    }

    fn active_session_id(&self) -> Option<String> {
        self.active_conversation()
            .and_then(|c| c.agy_conversation_id.clone())
    }

    pub fn selected_family(&self) -> Option<&AgyModelFamily> {
        self.agy_families.get(self.agy_selected_family)
    }

    pub fn selected_model(&self) -> Option<&AgyModel> {
        let fam = self.selected_family()?;
        fam.variants
            .iter()
            .find(|m| {
                m.effort
                    .as_deref()
                    .is_some_and(|e| e.eq_ignore_ascii_case(&self.agy_selected_effort))
            })
            .or_else(|| fam.variants.first())
    }

    pub fn selected_model_display(&self) -> String {
        if self.agy_loading_models && self.agy_families.is_empty() {
            return "Carregando modelos...".into();
        }
        if let Some(m) = self.selected_model() {
            if let Some(eff) = &m.effort {
                return format!("{} · {}", m.family, effort_label_pt(eff));
            }
            return m.family.clone();
        }
        if self.agy_available {
            "Conectar Antigravity".into()
        } else {
            "agy indisponível".into()
        }
    }

    pub fn can_nav_back(&self) -> bool {
        self.nav_index > 0
    }

    pub fn can_nav_forward(&self) -> bool {
        self.nav_index + 1 < self.nav_history.len()
    }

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
        let mut errs = 0usize;
        let mut warns = 0usize;
        for items in self.lsp_diagnostics.values() {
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

    fn alloc_id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }

    fn send_acp(&self, cmd: AcpCommand) {
        if let Some(tx) = &self.acp_tx {
            let _ = tx.send(cmd);
        }
    }

    fn send_lsp(&self, cmd: LspCommand) {
        if let Some(tx) = &self.lsp_tx {
            let _ = tx.send(cmd);
        }
    }

    fn active_editor_lsp_pos(&self) -> Option<(PathBuf, LspKind, PathBuf, u32, u32)> {
        if !self.lsp_enabled {
            return None;
        }
        let active_id = self.active_editor_tab?;
        let tab = self.editor_tabs.iter().find(|t| t.id == active_id)?;
        let kind = kind_for_path(&tab.path)?;
        let (line, col) = tab.content.cursor_position();
        Some((tab.lsp_root.clone(), kind, tab.path.clone(), line as u32, col as u32))
    }

    fn ensure_pty_for_active(&mut self) {
        let key = self.ensure_default_terminal_tab();
        if self.pty_spawned.contains(&key) {
            return;
        }
        if let Some(tx) = self.pty_tx.clone() {
            let cwd = self.active_cwd();
            self.pty_spawned.insert(key.clone());
            self.pty_buffers.entry(key.clone()).or_default();
            self.pty_notice = None;
            let _ = tx.send(PtyCommand::Spawn {
                key,
                cwd,
                cols: 100,
                rows: 30,
            });
        }
    }

    fn persist_state(&self) {
        let theme_mode = match self.theme_mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
        .to_string();

        let selected_family_name = self
            .selected_family()
            .map(|f| f.name.clone())
            .or_else(|| self.preferred_family_name.clone());
        let selected_effort = if !self.agy_families.is_empty() {
            Some(self.agy_selected_effort.clone())
        } else {
            self.preferred_effort.clone()
        };

        let state = PersistedState {
            version: 2,
            theme_mode,
            mode: self.mode.acp_id().to_string(),
            selected_family_name,
            selected_effort,
            lsp_enabled: self.lsp_enabled,
            panel_width: clamp_panel_width(self.panel_width),
            mcp_servers: self.mcp_servers.clone(),
            scheduled_tasks: self.scheduled_tasks.clone(),
            projects: self
                .projects
                .iter()
                .map(|p| PersistedProject {
                    id: p.id,
                    name: p.name.clone(),
                    path: p.path.to_string_lossy().into_owned(),
                    expanded: p.expanded,
                })
                .collect(),
            active_project_id: self.active_project_id,
            conversations: self
                .conversations
                .iter()
                .map(|c| PersistedConversation {
                    id: c.id,
                    project_id: c.project_id,
                    agy_conversation_id: c.agy_conversation_id.clone(),
                    worktree_path: c
                        .worktree_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                    worktree_branch: c.worktree_branch.clone(),
                    title: c.title.clone(),
                    created: c.created.to_rfc3339(),
                    updated_at: c.updated_at,
                    pinned: c.pinned,
                    messages: c
                        .messages
                        .iter()
                        .filter(|m| !m.streaming)
                        .map(|m| PersistedMessage {
                            role: match m.role {
                                Role::User => "user",
                                Role::Agent => "agent",
                            }
                            .to_string(),
                            mode: m.mode.acp_id().to_string(),
                            text: m.text.clone(),
                            created: m.created.to_rfc3339(),
                        })
                        .collect(),
                })
                .collect(),
            active_conversation_id: self.active_conversation_id,
        };

        let _ = save_state_to(&self.state_path, &state);
    }

    fn rebuild_tree(&mut self) {
        let root = self.active_cwd();
        self.tree_rows = build_visible_tree(&root, &self.expanded_dirs, 500);
    }

    fn open_file_in_editor(&mut self, path: PathBuf, line_no: Option<usize>) {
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

    fn ensure_session_for_conv(&self, conv_id: usize) {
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

    fn ensure_session_for_active(&self) {
        self.ensure_session_for_conv(self.active_conversation_id);
    }

    fn push_nav(&mut self, conv_id: usize) {
        if self.nav_history.get(self.nav_index) == Some(&conv_id) {
            return;
        }
        self.nav_history.truncate(self.nav_index + 1);
        self.nav_history.push(conv_id);
        self.nav_index = self.nav_history.len() - 1;
    }

    fn close_all_overlays(&mut self) {
        self.quick_open = false;
        self.overview_open = false;
        self.model_picker_open = false;
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.confirm_close_tab = None;
    }

    fn close_editor_tab_confirmed(&mut self, tab_id: usize) {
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
            }
            self.editor_notice = None;
        }
    }

    fn trigger_page_scan(&self) -> Task<Message> {
        let root = self.active_cwd();
        let fallback_root = root.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let (workflows, docs, lsp_detected) = scan_page_assets(&root);
                    (root, workflows, docs, lsp_detected)
                })
                .await
                .unwrap_or_else(|_| (fallback_root, Vec::new(), Vec::new(), Vec::new()))
            },
            |(root, workflows, docs, lsp_detected)| Message::PageScanLoaded {
                root,
                workflows,
                docs,
                lsp_detected,
            },
        )
    }

    fn trigger_text_search(&mut self) -> Task<Message> {
        self.text_search_gen += 1;
        let gen = self.text_search_gen;
        let root = self.active_cwd();
        let query = self.text_search_query.clone();
        if query.trim().is_empty() {
            self.text_search_results.clear();
            return Task::none();
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || search_text(&root, &query, 100))
                    .await
                    .unwrap_or_default()
            },
            move |res| Message::TextSearchLoaded(gen, res),
        )
    }

    fn trigger_quick_open_search(&mut self) -> Task<Message> {
        self.quick_open_gen += 1;
        let gen = self.quick_open_gen;
        let root = self.active_cwd();
        let query = self.quick_open_query.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || search_files(&root, &query, 25))
                    .await
                    .unwrap_or_default()
            },
            move |res| Message::QuickOpenLoaded(gen, res),
        )
    }

    fn switch_to_conversation(&mut self, conv_id: usize, record_nav: bool) -> Task<Message> {
        let Some(conv) = self.conversations.iter().find(|c| c.id == conv_id) else {
            return Task::none();
        };
        let proj_id = conv.project_id;
        self.active_conversation_id = conv_id;
        self.page = Page::Conversation;
        self.copied_msg_id = None;
        self.renaming_conversation_id = None;
        self.rename_conversation_input.clear();
        self.confirm_delete_conversation = None;
        self.close_all_overlays();
        self.confirm_discard_file = None;
        self.active_comment_target = None;
        self.active_comment_draft.clear();
        if record_nav {
            self.push_nav(conv_id);
        }
        self.active_project_id = proj_id;
        self.current_dir = self.active_cwd();
        self.expanded_dirs.clear();
        self.rebuild_tree();
        let search_task = if self.text_search_open && !self.text_search_query.trim().is_empty() {
            self.trigger_text_search()
        } else {
            Task::none()
        };
        if self.panel_tab == PanelTab::Terminal {
            self.ensure_pty_for_active();
        }
        self.ensure_session_for_active();
        self.persist_state();
        Task::batch([
            self.trigger_review_refresh(),
            self.trigger_page_scan(),
            search_task,
        ])
    }

    fn refresh_composer_popups(&mut self) {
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
            return;
        }
        self.slash_menu_open = false;

        if let Some(last_tok) = val.split_whitespace().last() {
            if !val.ends_with(' ') && last_tok.starts_with('@') {
                let q = &last_tok[1..];
                let q_low = q.to_ascii_lowercase();
                let mut items = Vec::new();
                if q_low.is_empty() || "diff".starts_with(&q_low) {
                    items.push(MentionItem {
                        label: "@diff".into(),
                        detail: "Alterações Git atuais (staged + working tree)".into(),
                        target: MentionTarget::GitDiff,
                    });
                }
                if q_low.is_empty() || "erros".starts_with(&q_low) || "lsp".starts_with(&q_low) {
                    let (errs, warns) = self.total_lsp_diagnostics();
                    items.push(MentionItem {
                        label: "@erros".into(),
                        detail: format!("Diagnósticos LSP ({} erros, {} avisos)", errs, warns),
                        target: MentionTarget::LspErrors,
                    });
                }
                let root = self.active_cwd();
                for fm in search_files(&root, q, 8) {
                    items.push(MentionItem {
                        label: format!("@{}", fm.rel_path),
                        detail: "Arquivo do workspace".into(),
                        target: MentionTarget::File(fm.path, fm.rel_path),
                    });
                }
                self.mention_results = items;
                self.mention_menu_open = !self.mention_results.is_empty();
                self.mention_selected = 0;
                return;
            }
        }
        self.mention_menu_open = false;
    }

    fn apply_mention_selection(&mut self, idx: usize) {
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

    fn apply_slash_selection(&mut self, idx: usize) -> Task<Message> {
        let Some(item) = self.slash_results.get(idx).copied() else {
            self.slash_menu_open = false;
            return Task::none();
        };
        self.slash_menu_open = false;
        match item.command {
            "/clear" | "/review" | "/diff" | "/plan" | "/fix-errors" => {
                self.composer_input = item.command.to_string();
                self.handle_send_prompt()
            }
            _ => {
                self.composer_input = format!("{} ", item.command);
                Task::none()
            }
        }
    }

    fn refresh_quick_open_preview(&mut self) {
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

    fn build_lsp_errors_text(&self) -> String {
        let root = self.active_cwd();
        let mut lines = Vec::new();
        for (path, items) in &self.lsp_diagnostics {
            let rel = path
                .strip_prefix(&root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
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

    fn resolve_mentions_to_resources_for_conv(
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
                    let candidate = root.join(cleaned.replace('/', "\\"));
                    if candidate.is_file() {
                        let t = MentionTarget::File(candidate, cleaned.to_string());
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
                MentionTarget::GitDiff => {
                    let mut cmd = std::process::Command::new("git");
                    cmd.args(["diff", "HEAD"]).current_dir(&root);
                    #[cfg(target_os = "windows")]
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.creation_flags(CREATE_NO_WINDOW);
                    }
                    let text = cmd
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                        .unwrap_or_default();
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

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ToggleTheme => {
                self.theme_mode = match self.theme_mode {
                    ThemeMode::Dark => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                };
                self.persist_state();
            }
            Message::ToggleSidebar => {
                if self.quick_open {
                    return Task::none();
                }
                self.sidebar_open = !self.sidebar_open;
            }
            Message::TogglePanel => {
                self.panel_open = !self.panel_open;
                if !self.panel_open {
                    self.cancel_panel_drag();
                }
            }
            Message::PanelSplitterHover(hovered) => {
                self.panel_splitter_hovered = hovered;
                if !hovered && !self.panel_dragging {
                    self.panel_cursor_x = None;
                }
            }
            Message::PanelResizeStart => {
                if self.shows_artifact_pane() {
                    self.panel_dragging = true;
                    self.panel_drag_start_x = self.panel_cursor_x;
                    self.panel_drag_start_width = self.panel_width;
                }
            }
            Message::PanelResizeMove(x) => {
                self.panel_cursor_x = Some(x);
                if self.panel_dragging {
                    if let Some(start_x) = self.panel_drag_start_x {
                        let delta = start_x - x;
                        self.panel_width =
                            clamp_panel_width((self.panel_drag_start_width + delta).round());
                    } else {
                        self.panel_drag_start_x = Some(x);
                        self.panel_drag_start_width = self.panel_width;
                    }
                }
            }
            Message::PanelResizeEnd => {
                if self.panel_dragging {
                    self.panel_dragging = false;
                    self.panel_drag_start_x = None;
                    if (self.panel_width - self.panel_drag_start_width).abs() >= 0.5 {
                        self.persist_state();
                    }
                }
            }
            Message::ToggleOverview => {
                let next = !self.overview_open;
                if next {
                    self.close_all_overlays();
                }
                self.overview_open = next;
            }
            Message::ToggleSearch => {
                self.search_open = !self.search_open;
                if !self.search_open {
                    self.search_query.clear();
                } else {
                    self.sidebar_open = true;
                    return text_input::focus(sidebar_search_input_id());
                }
            }
            Message::SetPage(page) => {
                self.close_all_overlays();
                if !matches!(page, Page::Conversation) {
                    self.cancel_panel_drag();
                }
                self.page = page;
                if matches!(page, Page::Automations | Page::Customizations | Page::Settings) {
                    return self.trigger_page_scan();
                }
            }
            Message::SelectTab(tab) => {
                self.panel_tab = tab;
                self.panel_open = true;
                self.overview_open = false;
                self.model_picker_open = false;
                self.quick_open = false;
                if tab == PanelTab::Files {
                    self.rebuild_tree();
                } else if tab == PanelTab::Review {
                    return self.trigger_review_refresh();
                } else if tab == PanelTab::Terminal {
                    self.ensure_pty_for_active();
                }
            }
            Message::NavBack => {
                if self.nav_index > 0 {
                    self.nav_index -= 1;
                    let id = self.nav_history[self.nav_index];
                    return self.switch_to_conversation(id, false);
                }
            }
            Message::NavForward => {
                if self.nav_index + 1 < self.nav_history.len() {
                    self.nav_index += 1;
                    let id = self.nav_history[self.nav_index];
                    return self.switch_to_conversation(id, false);
                }
            }
            Message::ToggleProject(proj_id) => {
                if let Some(proj) = self.projects.iter_mut().find(|p| p.id == proj_id) {
                    proj.expanded = !proj.expanded;
                }
                self.persist_state();
            }
            Message::SelectProject(proj_id) => {
                if !self.projects.iter().any(|p| p.id == proj_id) {
                    return Task::none();
                }
                let target_cid = self
                    .conversations
                    .iter()
                    .find(|c| c.project_id == proj_id)
                    .map(|c| c.id)
                    .unwrap_or_else(|| self.create_new_conversation(proj_id));
                return self.switch_to_conversation(target_cid, true);
            }
            Message::AddProjectDialog => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Abrir pasta como Projeto")
                    .pick_folder()
                {
                    if let Some(existing) = self.projects.iter().find(|p| p.path == path) {
                        let id = existing.id;
                        return self.update(Message::SelectProject(id));
                    }
                    let id = self.alloc_id();
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Projeto")
                        .to_string();
                    self.projects.push(Project {
                        id,
                        name,
                        path,
                        expanded: true,
                    });
                    let conv_id = self.create_new_conversation(id);
                    return self.switch_to_conversation(conv_id, true);
                }
            }
            Message::SelectConversation(conv_id) => {
                return self.switch_to_conversation(conv_id, true);
            }
            Message::NewConversation => {
                if self.quick_open {
                    return Task::none();
                }
                let proj_id = self.active_project_id;
                let conv_id = self.create_new_conversation(proj_id);
                self.push_nav(conv_id);
                self.page = Page::Conversation;
                self.composer_input.clear();
                self.composer_images.clear();
                self.composer_mentions.clear();
                self.renaming_conversation_id = None;
                self.rename_conversation_input.clear();
                self.confirm_delete_conversation = None;
                self.close_all_overlays();
                self.ensure_session_for_active();
                self.persist_state();
            }
            Message::ForkConversation => {
                let Some(src) = self.active_conversation().cloned() else {
                    return Task::none();
                };
                let new_conv_id = self.alloc_id();
                let base_title = src.title.strip_suffix(" (fork)").unwrap_or(&src.title);
                let short: String = base_title.chars().take(28).collect();
                let title = format!("{} (fork)", short);

                let mut msg_offset = 0usize;
                let cloned_messages: Vec<ChatMessage> = src
                    .messages
                    .into_iter()
                    .map(|mut m| {
                        let new_mid = self.next_id + 1 + msg_offset;
                        msg_offset += 1;
                        m.id = new_mid;
                        m.streaming = false;
                        m
                    })
                    .collect();
                self.next_id += msg_offset + 1;

                let now = Local::now();
                let forked = Conversation {
                    id: new_conv_id,
                    project_id: src.project_id,
                    agy_conversation_id: None,
                    worktree_path: None,
                    worktree_branch: None,
                    title,
                    created: now,
                    updated_at: Some(now.timestamp()),
                    pinned: false,
                    messages: cloned_messages,
                    artifacts: Vec::new(),
                    active_artifact: None,
                };
                self.conversations.insert(0, forked);
                self.active_conversation_id = new_conv_id;
                self.push_nav(new_conv_id);
                self.page = Page::Conversation;
                self.renaming_conversation_id = None;
                self.rename_conversation_input.clear();
                self.confirm_delete_conversation = None;
                self.close_all_overlays();
                self.persist_state();

                if let Some(source_sid) = src.agy_conversation_id {
                    let cwd = self.active_cwd();
                    let worker_key = self.worker_key_for_conv(new_conv_id);
                    self.send_acp(AcpCommand::ForkSession {
                        worker_key,
                        new_conv_id,
                        source_session_id: source_sid,
                        cwd,
                        mode: self.mode,
                        mcp_servers: self.mcp_servers.clone(),
                    });
                } else {
                    self.ensure_session_for_active();
                }
            }
            Message::DeleteConversation(conv_id) => {
                self.confirm_delete_conversation = None;
                if self.renaming_conversation_id == Some(conv_id) {
                    self.renaming_conversation_id = None;
                    self.rename_conversation_input.clear();
                }
                let conv_info = self.conversations.iter().find(|c| c.id == conv_id).map(|c| {
                    (
                        c.project_id,
                        c.worktree_path.clone(),
                        c.agy_conversation_id.clone(),
                    )
                });
                let Some((deleted_proj_id, wt_path_opt, agy_sid_opt)) = conv_info else {
                    return Task::none();
                };
                let removed_wt = wt_path_opt.is_some();
                let worker_key = if removed_wt {
                    worktree_worker_key(conv_id)
                } else {
                    MAIN_WORKER.into()
                };
                if removed_wt {
                    self.send_acp(AcpCommand::CloseWorker {
                        worker_key: worker_key.clone(),
                    });
                    if let Some(wt_path) = wt_path_opt {
                        let pty_key = wt_path.to_string_lossy().into_owned();
                        if let Some(tx) = &self.pty_tx {
                            let _ = tx.send(PtyCommand::Close {
                                key: pty_key.clone(),
                            });
                        }
                        self.pty_spawned.remove(&pty_key);
                        self.pty_buffers.remove(&pty_key);
                        self.pty_active_gen.remove(&pty_key);
                    }
                } else if self.runtimes.get(&conv_id).is_some_and(|r| r.running) {
                    if let Some(sid) = &agy_sid_opt {
                        self.send_acp(AcpCommand::Cancel {
                            worker_key: MAIN_WORKER.into(),
                            session_id: sid.clone(),
                        });
                    }
                }
                if let Some(sid) = agy_sid_opt {
                    self.loaded_sessions.remove(&(worker_key, sid));
                }
                self.runtimes.remove(&conv_id);

                if self.conversations.len() <= 1 {
                    let now = Local::now();
                    if let Some(c) = self.conversations.first_mut() {
                        c.messages.clear();
                        c.artifacts.clear();
                        c.active_artifact = None;
                        c.agy_conversation_id = None;
                        c.worktree_path = None;
                        c.worktree_branch = None;
                        c.title = "Nova conversa".into();
                        c.created = now;
                        c.updated_at = Some(now.timestamp());
                        c.pinned = false;
                        self.active_conversation_id = c.id;
                        self.active_project_id = c.project_id;
                    }
                    self.confirm_discard_file = None;
                    self.active_comment_target = None;
                    self.active_comment_draft.clear();
                    self.confirm_close_tab = None;
                    if removed_wt {
                        self.current_dir = self.active_cwd();
                        self.expanded_dirs.clear();
                        self.rebuild_tree();
                        self.ensure_session_for_active();
                        self.persist_state();
                        return Task::batch([
                            self.trigger_review_refresh(),
                            self.trigger_page_scan(),
                        ]);
                    }
                    self.ensure_session_for_active();
                    self.persist_state();
                    return Task::none();
                }

                self.conversations.retain(|c| c.id != conv_id);

                let mut new_history = Vec::with_capacity(self.nav_history.len());
                let mut new_index = 0usize;
                for (i, &id) in self.nav_history.iter().enumerate() {
                    if id == conv_id {
                        continue;
                    }
                    if new_history.last() != Some(&id) {
                        new_history.push(id);
                    }
                    if i <= self.nav_index {
                        new_index = new_history.len().saturating_sub(1);
                    }
                }
                self.nav_history = new_history;

                if self.active_conversation_id == conv_id {
                    let next_cid = self
                        .conversations
                        .iter()
                        .find(|c| c.project_id == deleted_proj_id && c.pinned)
                        .or_else(|| {
                            self.conversations
                                .iter()
                                .find(|c| c.project_id == deleted_proj_id)
                        })
                        .or_else(|| self.conversations.first())
                        .map(|c| c.id);
                    if let Some(next_cid) = next_cid {
                        if self.nav_history.is_empty() {
                            self.nav_history.push(next_cid);
                            self.nav_index = 0;
                            return self.switch_to_conversation(next_cid, false);
                        }
                        self.nav_index = new_index.min(self.nav_history.len() - 1);
                        let at_cursor = self.nav_history.get(self.nav_index) == Some(&next_cid);
                        return self.switch_to_conversation(next_cid, !at_cursor);
                    }
                } else {
                    self.nav_index = new_index.min(self.nav_history.len().saturating_sub(1));
                }
                self.persist_state();
            }
            Message::CreateWorktreeConversation(proj_id, custom_name) => {
                let Some(proj) = self.projects.iter().find(|p| p.id == proj_id).cloned() else {
                    return Task::none();
                };
                let task_name = custom_name.unwrap_or_else(|| "tarefa-paralela".into());
                self.worktree_notice = Some("Criando Git worktree isolado...".into());
                return Task::perform(
                    create_worktree(proj.path, task_name),
                    move |res| Message::WorktreeCreated(proj_id, res),
                );
            }
            Message::WorktreeCreated(proj_id, res) => match res {
                Ok(info) => {
                    let conv_id = self.alloc_id();
                    let short_branch = info
                        .branch
                        .strip_prefix("tucano/")
                        .unwrap_or(&info.branch)
                        .to_string();
                    let now = Local::now();
                    let conv = Conversation {
                        id: conv_id,
                        project_id: proj_id,
                        agy_conversation_id: None,
                        worktree_path: Some(info.path.clone()),
                        worktree_branch: Some(info.branch.clone()),
                        title: format!("wt: {}", short_branch),
                        created: now,
                        updated_at: Some(now.timestamp()),
                        pinned: false,
                        messages: Vec::new(),
                        artifacts: Vec::new(),
                        active_artifact: None,
                    };
                    self.conversations.insert(0, conv);
                    self.worktree_notice = Some(format!("Worktree criado: {}", info.branch));
                    return self.switch_to_conversation(conv_id, true);
                }
                Err(err) => {
                    self.worktree_notice = Some(format!("Erro worktree: {}", err));
                }
            },
            Message::MergeActiveWorktree => {
                let Some(conv) = self.active_conversation().cloned() else {
                    return Task::none();
                };
                let Some(branch) = conv.worktree_branch else {
                    return Task::none();
                };
                let Some(proj) = self.projects.iter().find(|p| p.id == conv.project_id).cloned()
                else {
                    return Task::none();
                };
                self.worktree_notice = Some(format!("Mesclando '{}'...", branch));
                return Task::perform(merge_worktree(proj.path, branch), move |res| {
                    Message::WorktreeMerged(conv.id, res)
                });
            }
            Message::WorktreeMerged(_conv_id, res) => match res {
                Ok(msg) => {
                    self.worktree_notice = Some(msg);
                    return self.trigger_review_refresh();
                }
                Err(err) => {
                    self.worktree_notice = Some(err);
                }
            },
            Message::RemoveActiveWorktree => {
                let Some(conv) = self.active_conversation().cloned() else {
                    return Task::none();
                };
                let Some(wt_path) = conv.worktree_path else {
                    return Task::none();
                };
                let Some(proj) = self.projects.iter().find(|p| p.id == conv.project_id).cloned()
                else {
                    return Task::none();
                };
                let wt_worker = worktree_worker_key(conv.id);
                self.abort_inflight_turns_for_worker(&wt_worker, "Worktree removido.");
                self.loaded_sessions.retain(|(wk, _)| wk != &wt_worker);
                self.send_acp(AcpCommand::CloseWorker {
                    worker_key: wt_worker,
                });
                let pty_key = wt_path.to_string_lossy().into_owned();
                if let Some(tx) = &self.pty_tx {
                    let _ = tx.send(PtyCommand::Close {
                        key: pty_key.clone(),
                    });
                }
                self.pty_spawned.remove(&pty_key);
                self.pty_buffers.remove(&pty_key);
                self.pty_active_gen.remove(&pty_key);
                self.worktree_notice = Some("Removendo worktree...".into());
                return Task::perform(
                    remove_worktree(proj.path, wt_path, conv.worktree_branch, true),
                    move |res| Message::WorktreeRemoved(conv.id, res),
                );
            }
            Message::WorktreeRemoved(conv_id, res) => match res {
                Ok(()) => {
                    let old_wt_wk = worktree_worker_key(conv_id);
                    self.loaded_sessions.retain(|(wk, _)| wk != &old_wt_wk);
                    if let Some(c) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
                        if let Some(old_sid) = c.agy_conversation_id.take() {
                            self.loaded_sessions
                                .remove(&(MAIN_WORKER.to_string(), old_sid));
                        }
                        c.worktree_path = None;
                        c.worktree_branch = None;
                    }
                    self.worktree_notice = Some("Worktree removido e limpo.".into());
                    self.confirm_discard_file = None;
                    self.active_comment_target = None;
                    self.active_comment_draft.clear();
                    self.current_dir = self.active_cwd();
                    self.expanded_dirs.clear();
                    self.rebuild_tree();
                    self.persist_state();
                    if conv_id == self.active_conversation_id {
                        self.ensure_session_for_active();
                    }
                    return Task::batch([
                        self.trigger_review_refresh(),
                        self.trigger_page_scan(),
                    ]);
                }
                Err(err) => {
                    self.worktree_notice = Some(err);
                }
            },
            Message::SearchChanged(q) => {
                self.search_query = q;
            }
            Message::ClearSearch => {
                self.search_query.clear();
            }
            Message::TogglePinConversation(conv_id) => {
                if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id) {
                    conv.pinned = !conv.pinned;
                    self.persist_state();
                }
            }
            Message::StartRenameConversation(conv_id) => {
                if let Some(title) = self
                    .conversations
                    .iter()
                    .find(|c| c.id == conv_id)
                    .map(|c| c.title.clone())
                {
                    self.close_all_overlays();
                    self.confirm_delete_conversation = None;
                    self.renaming_conversation_id = Some(conv_id);
                    self.rename_conversation_input = title;
                    return Task::batch([
                        text_input::focus(sidebar_rename_input_id()),
                        text_input::select_all(sidebar_rename_input_id()),
                    ]);
                }
            }
            Message::RenameConversationInputChanged(val) => {
                self.rename_conversation_input = val;
            }
            Message::CommitRenameConversation => {
                if let Some(conv_id) = self.renaming_conversation_id.take() {
                    let trimmed = self.rename_conversation_input.trim().to_string();
                    self.rename_conversation_input.clear();
                    if !trimmed.is_empty() {
                        if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == conv_id)
                        {
                            conv.title = trimmed;
                            self.persist_state();
                        }
                    }
                }
            }
            Message::CancelRenameConversation => {
                self.renaming_conversation_id = None;
                self.rename_conversation_input.clear();
            }
            Message::RequestDeleteConversation(conv_id) => {
                if self.conversations.iter().any(|c| c.id == conv_id) {
                    self.renaming_conversation_id = None;
                    self.rename_conversation_input.clear();
                    self.confirm_delete_conversation = Some(conv_id);
                }
            }
            Message::CancelDeleteConversation => {
                self.confirm_delete_conversation = None;
            }
            Message::ActivityPulseTick => {
                self.activity_pulse_phase = self.activity_pulse_phase.wrapping_add(1) % 4;
            }
            Message::ComposerChanged(v) => {
                self.composer_input = v;
                self.composer_notice = None;
                self.refresh_composer_popups();
            }
            Message::AttachFileToComposer => {
                let start_dir = self.active_cwd();
                if let Some(file) = rfd::FileDialog::new()
                    .set_directory(&start_dir)
                    .set_title("Mencionar arquivo no prompt")
                    .pick_file()
                {
                    let display = file
                        .strip_prefix(&start_dir)
                        .unwrap_or(&file)
                        .to_string_lossy()
                        .replace('\\', "/");
                    if !self.composer_input.is_empty() && !self.composer_input.ends_with(' ') {
                        self.composer_input.push(' ');
                    }
                    self.composer_input.push('@');
                    self.composer_input.push_str(&display);
                    self.composer_input.push(' ');
                    let target = MentionTarget::File(file, display);
                    if !self.composer_mentions.contains(&target) {
                        self.composer_mentions.push(target);
                    }
                }
            }
            Message::AttachImageFile => {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter("Imagens", &["png", "jpg", "jpeg"])
                    .set_title("Anexar imagem ao prompt")
                    .pick_file()
                {
                    const MAX_IMG: usize = 8 * 1024 * 1024;
                    match std::fs::read(&file) {
                        Ok(bytes) if bytes.len() <= MAX_IMG => {
                            let ext = file
                                .extension()
                                .and_then(|e| e.to_str())
                                .map(|s| s.to_ascii_lowercase())
                                .unwrap_or_default();
                            let mime_type = if ext == "jpg" || ext == "jpeg" {
                                "image/jpeg"
                            } else {
                                "image/png"
                            }
                            .to_string();
                            let name = file
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("imagem.png")
                                .to_string();
                            let id = self.alloc_id();
                            let handle = Handle::from_bytes(bytes.clone());
                            self.composer_images.push(AttachedImage {
                                id,
                                name,
                                mime_type,
                                bytes,
                                handle,
                            });
                            self.composer_notice = None;
                        }
                        Ok(_) => {
                            self.composer_notice = Some("Imagem muito grande (limite: 8 MB).".into());
                        }
                        Err(e) => {
                            self.composer_notice = Some(format!("Erro ao ler imagem: {}", e));
                        }
                    }
                }
            }
            Message::PasteImageFromClipboard => {
                match arboard::Clipboard::new().and_then(|mut cb| cb.get_image()) {
                    Ok(img) => {
                        const MAX_IMG: usize = 8 * 1024 * 1024;
                        let w = img.width as u32;
                        let h = img.height as u32;
                        if let Some(rgba) =
                            image::RgbaImage::from_raw(w, h, img.bytes.into_owned())
                        {
                            let mut png_bytes = Vec::new();
                            if image::DynamicImage::ImageRgba8(rgba)
                                .write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
                                .is_ok()
                            {
                                if png_bytes.len() > MAX_IMG {
                                    self.composer_notice =
                                        Some("Imagem colada muito grande (limite: 8 MB).".into());
                                } else {
                                    let id = self.alloc_id();
                                    let handle = Handle::from_bytes(png_bytes.clone());
                                    self.composer_images.push(AttachedImage {
                                        id,
                                        name: format!(
                                            "clipboard-{}.png",
                                            self.composer_images.len() + 1
                                        ),
                                        mime_type: "image/png".into(),
                                        bytes: png_bytes,
                                        handle,
                                    });
                                    self.composer_notice =
                                        Some("Imagem colada da área de transferência.".into());
                                }
                            } else {
                                self.composer_notice =
                                    Some("Falha ao codificar imagem colada como PNG.".into());
                            }
                        } else {
                            self.composer_notice =
                                Some("Formato de imagem inválido na área de transferência.".into());
                        }
                    }
                    Err(_) => {
                        self.composer_notice =
                            Some("Nenhuma imagem na área de transferência (copie um print antes).".into());
                    }
                }
            }
            Message::RemoveComposerImage(id) => {
                self.composer_images.retain(|img| img.id != id);
            }
            Message::RemoveComposerMention(idx) => {
                if idx < self.composer_mentions.len() {
                    self.composer_mentions.remove(idx);
                }
            }
            Message::SelectMentionItem(idx) => {
                self.apply_mention_selection(idx);
            }
            Message::SelectSlashItem(idx) => {
                return self.apply_slash_selection(idx);
            }
            Message::PopupUp => {
                if self.quick_open {
                    if !self.quick_open_results.is_empty() {
                        self.quick_open_index = self.quick_open_index.saturating_sub(1);
                        self.refresh_quick_open_preview();
                    }
                } else if self.page == Page::Conversation
                    && !self.overview_open
                    && !self.model_picker_open
                    && self.confirm_close_tab.is_none()
                {
                    if self.mention_menu_open {
                        self.mention_selected = self.mention_selected.saturating_sub(1);
                    } else if self.slash_menu_open {
                        self.slash_selected = self.slash_selected.saturating_sub(1);
                    }
                }
            }
            Message::PopupDown => {
                if self.quick_open {
                    if !self.quick_open_results.is_empty() {
                        self.quick_open_index =
                            (self.quick_open_index + 1).min(self.quick_open_results.len() - 1);
                        self.refresh_quick_open_preview();
                    }
                } else if self.page == Page::Conversation
                    && !self.overview_open
                    && !self.model_picker_open
                    && self.confirm_close_tab.is_none()
                {
                    if self.mention_menu_open {
                        if !self.mention_results.is_empty() {
                            self.mention_selected =
                                (self.mention_selected + 1).min(self.mention_results.len() - 1);
                        }
                    } else if self.slash_menu_open && !self.slash_results.is_empty() {
                        self.slash_selected =
                            (self.slash_selected + 1).min(self.slash_results.len() - 1);
                    }
                }
            }
            Message::PopupAccept => {
                if self.quick_open {
                    if let Some(fm) = self.quick_open_results.get(self.quick_open_index).cloned() {
                        self.quick_open = false;
                        self.open_file_in_editor(fm.path, None);
                    }
                } else if self.page == Page::Conversation
                    && !self.overview_open
                    && !self.model_picker_open
                    && self.confirm_close_tab.is_none()
                {
                    if self.mention_menu_open {
                        self.apply_mention_selection(self.mention_selected);
                    } else if self.slash_menu_open {
                        return self.apply_slash_selection(self.slash_selected);
                    }
                }
            }
            Message::PopupEscape => {
                if self.panel_dragging {
                    self.panel_dragging = false;
                    self.panel_drag_start_x = None;
                    self.panel_width = clamp_panel_width(self.panel_drag_start_width);
                } else if self.renaming_conversation_id.is_some() {
                    self.renaming_conversation_id = None;
                    self.rename_conversation_input.clear();
                } else if self.confirm_delete_conversation.is_some() {
                    self.confirm_delete_conversation = None;
                } else if self.confirm_close_tab.is_some() {
                    self.confirm_close_tab = None;
                } else if self.quick_open {
                    self.quick_open = false;
                } else if self.mention_menu_open {
                    self.mention_menu_open = false;
                } else if self.slash_menu_open {
                    self.slash_menu_open = false;
                } else if self.model_picker_open {
                    self.model_picker_open = false;
                } else if self.overview_open {
                    self.overview_open = false;
                }
            }
            Message::ToggleMode => {
                self.mode = self.mode.next();
                if let Some(sid) = self.active_session_id() {
                    let worker_key = self.worker_key_for_conv(self.active_conversation_id);
                    self.send_acp(AcpCommand::SetConfig {
                        worker_key,
                        session_id: sid,
                        config_id: "mode".into(),
                        value: self.mode.acp_id().into(),
                    });
                }
                self.persist_state();
            }
            Message::CancelTurn => {
                let cid = self.active_conversation_id;
                let sid_opt = self.active_session_id();
                let worker_key = self.worker_key_for_conv(cid);
                let had_queued = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.queued_prompt.take())
                    .is_some();
                if let Some(rt) = self.runtimes.get_mut(&cid) {
                    rt.cancel_requested = true;
                }
                let is_main = worker_key == MAIN_WORKER;
                let acp_disconnected = self.acp_tx.is_none() || (is_main && !self.acp_connected);

                if let Some(sid) = sid_opt.as_ref() {
                    if !had_queued && !acp_disconnected {
                        self.send_acp(AcpCommand::Cancel {
                            worker_key,
                            session_id: sid.clone(),
                        });
                    }
                }

                if had_queued || sid_opt.is_none() || acp_disconnected {
                    let mut target_msg_id = None;
                    let mut elapsed = 0.01f32;
                    if let Some(rt) = self.runtimes.get_mut(&cid) {
                        rt.running = false;
                        rt.cancel_requested = false;
                        elapsed = rt
                            .turn_started
                            .take()
                            .map(|t| t.elapsed().as_secs_f32())
                            .unwrap_or(0.01);
                        target_msg_id = rt.active_agent_msg_id.take();
                        rt.pending_permission = None;
                    }
                    if let Some(conv) = self.active_conversation_mut() {
                        for msg in &mut conv.messages {
                            if msg.streaming || target_msg_id == Some(msg.id) {
                                if msg.streaming {
                                    msg.streaming = false;
                                    if let Some(w) = msg.work.as_mut() {
                                        w.seconds = elapsed.max(0.01);
                                    }
                                    if msg.text.trim().is_empty() {
                                        msg.text = "Execução cancelada pelo usuário.".into();
                                    }
                                }
                            }
                        }
                        conv.updated_at = Some(Local::now().timestamp());
                    }
                    self.persist_state();
                } else if let Some(rt) = self.runtimes.get_mut(&cid) {
                    rt.pending_permission = None;
                }
            }
            Message::ResendPromptForMessage(agent_msg_id) => {
                if self.is_active_running() {
                    return Task::none();
                }
                let prompt = self
                    .active_conversation()
                    .and_then(|c| prompt_preceding_message(&c.messages, agent_msg_id));
                if let Some(prompt) = prompt {
                    let cid = self.active_conversation_id;
                    return self.dispatch_prompt_for_conv(cid, prompt, Vec::new(), Vec::new());
                }
            }
            Message::RemoveQueuedPrompt(idx) => {
                let cid = self.active_conversation_id;
                if let Some(rt) = self.runtimes.get_mut(&cid) {
                    if idx < rt.queued_prompts.len() {
                        rt.queued_prompts.remove(idx);
                    }
                }
            }
            Message::ClearQueuedPrompts => {
                let cid = self.active_conversation_id;
                if let Some(rt) = self.runtimes.get_mut(&cid) {
                    rt.queued_prompts.clear();
                }
            }
            Message::DispatchNextQueuedPrompt => {
                if self.is_active_running() {
                    return Task::none();
                }
                let cid = self.active_conversation_id;
                let next = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.queued_prompts.pop_front());
                if let Some(prompt) = next {
                    return self.dispatch_prompt_for_conv(cid, prompt, Vec::new(), Vec::new());
                }
            }
            Message::RespondPermission(rpc_id, option_id) => {
                let mut target_worker = self.worker_key_for_conv(self.active_conversation_id);
                if let Some((cid, rt)) = self.runtimes.iter_mut().find(|(_, r)| {
                    r.pending_permission.as_ref().map(|p| p.rpc_id) == Some(rpc_id)
                }) {
                    target_worker = if self
                        .conversations
                        .iter()
                        .find(|c| c.id == *cid)
                        .is_some_and(|c| c.worktree_path.is_some())
                    {
                        worktree_worker_key(*cid)
                    } else {
                        MAIN_WORKER.into()
                    };
                    rt.pending_permission = None;
                }
                self.send_acp(AcpCommand::ReplyPermission {
                    worker_key: target_worker,
                    rpc_id,
                    option_id,
                });
            }
            Message::Acp(ev) => {
                return self.handle_acp_event(ev);
            }
            Message::ModelsLoaded(res) => {
                self.agy_loading_models = false;
                if let Ok(families) = res {
                    self.agy_available = true;
                    if !families.is_empty() || self.agy_families.is_empty() {
                        if self.preferred_family_name.is_none() {
                            if let Some(cur) = self.selected_family() {
                                self.preferred_family_name = Some(cur.name.clone());
                            }
                        }
                        if self.preferred_effort.is_none() && !self.agy_families.is_empty() {
                            self.preferred_effort = Some(self.agy_selected_effort.clone());
                        }
                        self.agy_families = families;
                        self.normalize_model_selection();
                    }
                } else if let Err(err) = res {
                    self.agy_available = find_agy_binary().is_some();
                    if self.agy_families.is_empty() {
                        self.agy_status_error = Some(err);
                    }
                }
            }
            Message::UsageLoaded(res) => {
                self.agy_loading_usage = false;
                match res {
                    Ok(quotas) => {
                        self.agy_usage_error = None;
                        self.agy_quotas = quotas;
                    }
                    Err(err) => {
                        self.agy_usage_error = Some(err);
                    }
                }
            }
            Message::RefreshAgy => {
                self.agy_available = find_agy_binary().is_some();
                self.agy_loading_models = true;
                self.agy_loading_usage = true;
                self.agy_status_error = None;
                self.agy_usage_error = None;
                self.ensure_session_for_active();
                return Task::batch([
                    fetch_models_task(),
                    fetch_usage_task(),
                    self.trigger_page_scan(),
                ]);
            }
            Message::ToggleModelPicker => {
                let next = !self.model_picker_open;
                if next {
                    self.close_all_overlays();
                }
                self.model_picker_open = next;
            }
            Message::ModelSearchChanged(q) => {
                self.model_search = q;
            }
            Message::SelectModelFamily(idx) => {
                if let Some(fam) = self.agy_families.get(idx).cloned() {
                    self.agy_selected_family = idx;
                    self.preferred_family_name = Some(fam.name.clone());
                    let has_effort = fam.variants.iter().any(|v| {
                        v.effort
                            .as_deref()
                            .is_some_and(|e| e.eq_ignore_ascii_case(&self.agy_selected_effort))
                    });
                    if !has_effort {
                        if let Some(eff) = fam.variants.iter().find_map(|v| v.effort.clone()) {
                            self.agy_selected_effort = eff;
                        }
                    }
                    self.preferred_effort = Some(self.agy_selected_effort.clone());
                    if let Some(sid) = self.active_session_id() {
                        let worker_key = self.worker_key_for_conv(self.active_conversation_id);
                        self.send_acp(AcpCommand::SetConfig {
                            worker_key: worker_key.clone(),
                            session_id: sid.clone(),
                            config_id: "model".into(),
                            value: fam.acp_value,
                        });
                        if let Some(m) = self.selected_model() {
                            if let Some(eff) = &m.effort {
                                self.send_acp(AcpCommand::SetConfig {
                                    worker_key,
                                    session_id: sid,
                                    config_id: "thought_level".into(),
                                    value: eff.to_ascii_lowercase(),
                                });
                            }
                        }
                    }
                    self.persist_state();
                }
            }
            Message::SelectEffort(effort) => {
                self.agy_selected_effort = effort.clone();
                self.preferred_effort = Some(effort.clone());
                if let Some(sid) = self.active_session_id() {
                    let worker_key = self.worker_key_for_conv(self.active_conversation_id);
                    self.send_acp(AcpCommand::SetConfig {
                        worker_key,
                        session_id: sid,
                        config_id: "thought_level".into(),
                        value: effort.to_ascii_lowercase(),
                    });
                }
                self.persist_state();
            }
            Message::AgyLogin => {
                if let Err(e) = launch_login() {
                    self.agy_status_error = Some(e);
                }
            }
            Message::AgyLogout => {
                if let Err(e) = launch_logout() {
                    self.agy_status_error = Some(e);
                }
            }
            Message::QuickAction(kind) => match kind {
                QuickKind::ScanWorkspace => {
                    return self.run_local_workspace_scan("Inspecionar arquivos do workspace".into());
                }
                QuickKind::CheckGit => {
                    self.panel_open = true;
                    self.panel_tab = PanelTab::Review;
                    return self.trigger_review_refresh();
                }
                QuickKind::OpenTerminal => {
                    self.panel_open = true;
                    self.panel_tab = PanelTab::Terminal;
                    self.ensure_pty_for_active();
                }
            },
            Message::SendPrompt => {
                if self.mention_menu_open {
                    self.apply_mention_selection(self.mention_selected);
                    return Task::none();
                }
                if self.slash_menu_open {
                    let t = self.composer_input.trim();
                    let is_exact = matches!(t, "/clear" | "/review" | "/diff" | "/plan" | "/fix-errors");
                    if !is_exact {
                        return self.apply_slash_selection(self.slash_selected);
                    }
                    self.slash_menu_open = false;
                }
                return self.handle_send_prompt();
            }
            Message::ToggleWorkLog(msg_id) => {
                if let Some(conv) = self.active_conversation_mut() {
                    if let Some(msg) = conv.messages.iter_mut().find(|m| m.id == msg_id) {
                        if let Some(w) = msg.work.as_mut() {
                            w.expanded = !w.expanded;
                        }
                    }
                }
            }
            Message::OpenArtifact(art_id) => {
                if let Some(conv) = self.active_conversation_mut() {
                    conv.active_artifact = Some(art_id);
                }
                self.panel_open = true;
                self.panel_tab = PanelTab::Summary;
                self.overview_open = false;
            }
            Message::OpenLink(url) => {
                if let Some(path) = parse_file_uri(&url) {
                    if path.is_file() {
                        self.open_file_in_editor(path, None);
                    }
                } else if url.starts_with("https://") || url.starts_with("http://") {
                    open_in_browser(&url);
                }
            }
            Message::OpenFileInBrowser(path) => {
                open_in_browser(&path_to_file_uri(&path));
            }
            Message::CopyText(msg_id, text) => {
                self.copied_msg_id = Some(msg_id);
                return iced::clipboard::write(text);
            }
            Message::OpenFile(path) => {
                self.open_file_in_editor(path, None);
            }
            Message::RefreshFiles => {
                self.rebuild_tree();
            }
            Message::EditorAction(tab_id, action) => {
                let is_edit = action.is_edit();
                let mut lsp_update: Option<(PathBuf, PathBuf, i32, String)> = None;
                if let Some(tab) = self.editor_tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.content.perform(action);
                    if is_edit {
                        tab.dirty = true;
                        tab.lsp_version += 1;
                        self.editor_notice = None;
                        if self.lsp_enabled {
                            lsp_update = Some((
                                tab.lsp_root.clone(),
                                tab.path.clone(),
                                tab.lsp_version,
                                tab.content.text(),
                            ));
                        }
                    }
                }
                if let Some((lsp_root, path, version, text)) = lsp_update {
                    if let Some(kind) = kind_for_path(&path) {
                        self.send_lsp(LspCommand::DidChange {
                            root: lsp_root,
                            kind,
                            path,
                            version,
                            text,
                        });
                    }
                }
            }
            Message::SelectEditorTab(tab_id) => {
                if self.editor_tabs.iter().any(|t| t.id == tab_id) {
                    self.active_editor_tab = Some(tab_id);
                    self.editor_notice = None;
                    self.panel_tab = PanelTab::Editor;
                    self.panel_open = true;
                }
            }
            Message::CloseEditorTab(tab_id) => {
                if let Some(tab) = self.editor_tabs.iter().find(|t| t.id == tab_id) {
                    if tab.dirty {
                        self.confirm_close_tab = Some(tab_id);
                        return Task::none();
                    }
                }
                self.close_editor_tab_confirmed(tab_id);
            }
            Message::ConfirmCloseEditorTab(tab_id) => {
                self.confirm_close_tab = None;
                self.close_editor_tab_confirmed(tab_id);
            }
            Message::CancelCloseEditorTab => {
                self.confirm_close_tab = None;
            }
            Message::SaveActiveEditorTab => {
                if self.quick_open {
                    return Task::none();
                }
                let Some(active_id) = self.active_editor_tab else {
                    return Task::none();
                };
                let mut saved_info: Option<(PathBuf, PathBuf, String)> = None;
                if let Some(tab) = self.editor_tabs.iter_mut().find(|t| t.id == active_id) {
                    let body = tab.content.text();
                    match std::fs::write(&tab.path, body.as_bytes()) {
                        Ok(()) => {
                            tab.dirty = false;
                            self.editor_notice = Some("Salvo".into());
                            saved_info = Some((tab.lsp_root.clone(), tab.path.clone(), body));
                        }
                        Err(e) => {
                            self.editor_notice = Some(format!("Erro ao salvar: {}", e));
                        }
                    }
                }
                if let Some((lsp_root, path, text)) = saved_info {
                    if self.lsp_enabled {
                        if let Some(kind) = kind_for_path(&path) {
                            self.send_lsp(LspCommand::DidSave {
                                root: lsp_root,
                                kind,
                                path,
                                text,
                            });
                        }
                    }
                    self.rebuild_tree();
                    return self.trigger_review_refresh();
                }
            }
            Message::SendSelectionToChat => {
                let Some(active_id) = self.active_editor_tab else {
                    return Task::none();
                };
                let Some(tab) = self.editor_tabs.iter().find(|t| t.id == active_id) else {
                    return Task::none();
                };
                let root = self.active_cwd();
                let rel = tab
                    .path
                    .strip_prefix(&root)
                    .unwrap_or(&tab.path)
                    .to_string_lossy()
                    .replace('\\', "/");

                let snippet = tab
                    .content
                    .selection()
                    .filter(|s| !s.trim().is_empty())
                    .map(|sel| {
                        let lang = crate::ui::editor::extension_to_syntax(&tab.path);
                        format!("\n@{}\n```{}\n{}\n```\n", rel, lang, sel.trim_end())
                    })
                    .unwrap_or_else(|| format!("@{} ", rel));

                if !self.composer_input.is_empty() && !self.composer_input.ends_with([' ', '\n']) {
                    self.composer_input.push(' ');
                }
                self.composer_input.push_str(&snippet);
                self.page = Page::Conversation;
            }
            Message::ToggleTreeDir(path) => {
                if !self.expanded_dirs.insert(path.clone()) {
                    self.expanded_dirs.remove(&path);
                }
                self.rebuild_tree();
            }
            Message::ToggleTextSearch => {
                if self.quick_open {
                    return Task::none();
                }
                self.text_search_open = !self.text_search_open;
                self.panel_open = true;
                self.panel_tab = PanelTab::Files;
                if self.text_search_open {
                    return self.trigger_text_search();
                } else {
                    self.text_search_gen += 1;
                    self.text_search_query.clear();
                    self.text_search_results.clear();
                }
            }
            Message::TextSearchChanged(q) => {
                self.text_search_query = q;
                return self.trigger_text_search();
            }
            Message::TextSearchLoaded(gen, results) => {
                if self.text_search_gen == gen && self.text_search_open {
                    self.text_search_results = results;
                }
            }
            Message::OpenSearchMatch(path, line_no) => {
                self.open_file_in_editor(path, Some(line_no));
            }
            Message::ToggleQuickOpen => {
                let next = !self.quick_open;
                if next {
                    self.close_all_overlays();
                    self.quick_open = true;
                    self.quick_open_query.clear();
                    self.quick_open_index = 0;
                    self.quick_open_results.clear();
                    self.quick_open_preview_path = None;
                    self.quick_open_preview_content = text_editor::Content::new();
                    self.quick_open_preview_note = None;
                    return self.trigger_quick_open_search();
                } else {
                    self.quick_open = false;
                }
            }
            Message::QuickOpenQueryChanged(q) => {
                self.quick_open_query = q;
                return self.trigger_quick_open_search();
            }
            Message::QuickOpenLoaded(gen, results) => {
                if self.quick_open_gen == gen && self.quick_open {
                    self.quick_open_results = results;
                    self.quick_open_index = 0;
                    self.refresh_quick_open_preview();
                }
            }
            Message::QuickOpenPreviewHighlight(idx) => {
                if idx < self.quick_open_results.len() {
                    self.quick_open_index = idx;
                    self.refresh_quick_open_preview();
                }
            }
            Message::QuickOpenPreviewAction(action) => {
                if !action.is_edit() {
                    self.quick_open_preview_content.perform(action);
                }
            }
            Message::QuickOpenSelect(path) => {
                self.quick_open = false;
                self.open_file_in_editor(path, None);
            }
            Message::CloseQuickOpen => {
                self.quick_open = false;
            }
            Message::PageScanLoaded {
                root,
                workflows,
                docs,
                lsp_detected,
            } => {
                if root == self.active_cwd() {
                    self.cached_workflow_files = workflows;
                    self.cached_customization_docs = docs;
                    self.cached_lsp_detected = lsp_detected;
                }
            }
            Message::Noop => {}
            Message::RefreshReview => {
                return self.trigger_review_refresh();
            }
            Message::ReviewLoaded(conv_id, review) => {
                if self.active_conversation_id == conv_id {
                    self.review = review;
                }
            }
            Message::OpenDiffComment {
                file,
                line,
                snippet,
            } => {
                self.active_comment_target = Some((file, line, snippet));
                self.active_comment_draft.clear();
            }
            Message::DiffCommentDraftChanged(v) => {
                self.active_comment_draft = v;
            }
            Message::SaveDiffComment => {
                let body = self.active_comment_draft.trim().to_string();
                if let Some((file, line, snippet)) = self.active_comment_target.take() {
                    if !body.is_empty() {
                        let id = self.alloc_id();
                        self.diff_comments.push(DiffComment {
                            id,
                            file,
                            line,
                            snippet,
                            body,
                        });
                    }
                }
                self.active_comment_draft.clear();
            }
            Message::CancelDiffComment => {
                self.active_comment_target = None;
                self.active_comment_draft.clear();
            }
            Message::DeleteDiffComment(id) => {
                self.diff_comments.retain(|c| c.id != id);
            }
            Message::SendDiffCommentsToAgent => {
                if self.diff_comments.is_empty() {
                    return Task::none();
                }
                let prompt = format_diff_comments_prompt(&self.diff_comments);
                self.diff_comments.clear();
                self.active_comment_target = None;
                self.composer_input = prompt;
                self.page = Page::Conversation;
                return self.handle_send_prompt();
            }
            Message::GitStageFile(file) => {
                let cwd = self.active_cwd();
                let cid = self.active_conversation_id;
                return run_git_action_task(
                    cid,
                    cwd,
                    vec!["add".into(), "--".into(), file.clone()],
                    format!("Staged: {}", file),
                );
            }
            Message::GitUnstageFile(file) => {
                let cwd = self.active_cwd();
                let cid = self.active_conversation_id;
                return run_git_action_task(
                    cid,
                    cwd,
                    vec!["restore".into(), "--staged".into(), "--".into(), file.clone()],
                    format!("Unstaged: {}", file),
                );
            }
            Message::GitAskDiscardFile(file) => {
                let is_untracked = match &self.review {
                    Review::Changes(files) => files
                        .iter()
                        .find(|f| f.path == file)
                        .is_some_and(|f| f.untracked),
                    _ => false,
                };
                self.confirm_discard_file = Some((file, is_untracked));
            }
            Message::GitConfirmDiscardFile(file, is_untracked) => {
                self.confirm_discard_file = None;
                let cwd = self.active_cwd();
                let cid = self.active_conversation_id;
                let args = if is_untracked {
                    vec!["clean".into(), "-f".into(), "--".into(), file.clone()]
                } else {
                    vec!["checkout".into(), "--".into(), file.clone()]
                };
                return run_git_action_task(cid, cwd, args, format!("Descartado: {}", file));
            }
            Message::GitCancelDiscard => {
                self.confirm_discard_file = None;
            }
            Message::CommitMessageChanged(v) => {
                self.commit_message = v;
            }
            Message::GitCommit => {
                let msg = self.commit_message.trim().to_string();
                if msg.is_empty() {
                    self.git_action_notice = Some("Digite uma mensagem de commit.".into());
                    return Task::none();
                }
                let cwd = self.active_cwd();
                let cid = self.active_conversation_id;
                self.commit_message.clear();
                return run_git_action_task(
                    cid,
                    cwd,
                    vec!["commit".into(), "-m".into(), msg],
                    "Commit realizado com sucesso.".into(),
                );
            }
            Message::GitActionFinished(cid, res) => {
                if self.active_conversation_id == cid {
                    match res {
                        Ok(msg) => {
                            self.git_action_notice = Some(msg);
                            self.rebuild_tree();
                            return self.trigger_review_refresh();
                        }
                        Err(err) => {
                            self.git_action_notice = Some(err);
                        }
                    }
                }
            }
            Message::Pty(ev) => match ev {
                PtyEvent::Ready(tx) => {
                    self.pty_tx = Some(tx);
                    if self.panel_tab == PanelTab::Terminal {
                        self.ensure_pty_for_active();
                    }
                }
                PtyEvent::Spawned { key, session_id } => {
                    self.pty_active_gen.insert(key, session_id);
                }
                PtyEvent::Output {
                    key,
                    session_id,
                    bytes,
                } => {
                    if session_id != 0
                        && self
                            .pty_active_gen
                            .get(&key)
                            .copied()
                            .is_some_and(|g| g != session_id)
                    {
                        return Task::none();
                    }
                    self.pty_buffers.entry(key).or_default().feed(&bytes);
                }
                PtyEvent::Exited {
                    key,
                    session_id,
                    status,
                } => {
                    if session_id != 0
                        && self
                            .pty_active_gen
                            .get(&key)
                            .copied()
                            .is_some_and(|g| g != session_id)
                    {
                        return Task::none();
                    }
                    self.pty_spawned.remove(&key);
                    self.pty_buffers
                        .entry(key)
                        .or_default()
                        .feed(format!("\r\n[Processo PowerShell {}]\r\n", status).as_bytes());
                }
                PtyEvent::Error {
                    key,
                    session_id,
                    message,
                } => {
                    if session_id == 0
                        || self
                            .pty_active_gen
                            .get(&key)
                            .copied()
                            .unwrap_or(session_id)
                            == session_id
                    {
                        self.pty_spawned.remove(&key);
                        self.pty_notice = Some(message);
                    }
                }
            },
            Message::TermInputChanged(val) => {
                self.term_input = val;
            }
            Message::RunTermCommand => {
                let cmd = self.term_input.trim().to_string();
                if cmd.is_empty() {
                    return Task::none();
                }
                self.term_input.clear();
                self.ensure_pty_for_active();
                let key = self.active_pty_key();
                if let Some(tx) = &self.pty_tx {
                    let _ = tx.send(PtyCommand::Write {
                        key,
                        data: format!("{}\r\n", cmd).into_bytes(),
                    });
                }
            }
            Message::PtySendCtrlC => {
                let key = self.active_pty_key();
                if let Some(tx) = &self.pty_tx {
                    let _ = tx.send(PtyCommand::Write {
                        key,
                        data: vec![0x03],
                    });
                }
            }
            Message::PtyRestart => {
                let key = self.active_pty_key();
                self.pty_buffers.entry(key.clone()).or_default().clear();
                self.pty_spawned.remove(&key);
                self.ensure_pty_for_active();
            }
            Message::ClearTerminal => {
                let key = self.active_pty_key();
                self.pty_buffers.entry(key).or_default().clear();
            }
            Message::NewTerminalTab => {
                let cwd = self.active_cwd();
                let _ = self.ensure_default_terminal_tab();
                let count = self.terminal_tabs.iter().filter(|t| t.cwd == cwd).count();
                let id = self.alloc_id();
                let pty_key = format!("{}#{}", cwd.to_string_lossy(), id);
                self.terminal_tabs.push(TerminalTab {
                    id,
                    title: format!("Terminal {}", count + 1),
                    cwd: cwd.clone(),
                    pty_key,
                });
                self.active_terminal_tab.insert(cwd, id);
                self.ensure_pty_for_active();
            }
            Message::SelectTerminalTab(tab_id) => {
                let cwd = self.active_cwd();
                if self.terminal_tabs.iter().any(|t| t.id == tab_id && t.cwd == cwd) {
                    self.active_terminal_tab.insert(cwd, tab_id);
                    self.ensure_pty_for_active();
                }
            }
            Message::CloseTerminalTab(tab_id) => {
                if let Some(pos) = self.terminal_tabs.iter().position(|t| t.id == tab_id) {
                    let removed = self.terminal_tabs.remove(pos);
                    self.pty_spawned.remove(&removed.pty_key);
                    self.pty_buffers.remove(&removed.pty_key);
                    self.pty_active_gen.remove(&removed.pty_key);
                    if let Some(tx) = &self.pty_tx {
                        let _ = tx.send(PtyCommand::Close { key: removed.pty_key });
                    }
                    let next_id = self
                        .terminal_tabs
                        .iter()
                        .find(|t| t.cwd == removed.cwd)
                        .map(|t| t.id);
                    if let Some(nid) = next_id {
                        self.active_terminal_tab.insert(removed.cwd, nid);
                    } else {
                        self.active_terminal_tab.remove(&removed.cwd);
                    }
                }
            }
            Message::Lsp(ev) => match ev {
                LspEvent::Ready(tx) => {
                    self.lsp_tx = Some(tx);
                }
                LspEvent::ServerStatus { kind, root, status } => {
                    self.lsp_statuses.insert((kind, root), status);
                }
                LspEvent::Diagnostics { path, items } => {
                    if items.is_empty() {
                        self.lsp_diagnostics.remove(&path);
                    } else {
                        self.lsp_diagnostics.insert(path, items);
                    }
                }
                LspEvent::DefinitionResult { locations } => {
                    if let Some(loc) = locations.first() {
                        self.open_file_in_editor(loc.path.clone(), Some(loc.line as usize + 1));
                        self.editor_notice = Some(format!(
                            "Definição: {}:{}",
                            loc.path.file_name().and_then(|n| n.to_str()).unwrap_or("arquivo"),
                            loc.line + 1
                        ));
                    } else {
                        self.editor_notice = Some("Nenhuma definição encontrada pelo LSP.".into());
                    }
                }
                LspEvent::HoverResult { markdown } => {
                    if markdown.trim().is_empty() {
                        self.lsp_hover_text = None;
                        self.editor_notice = Some("Sem informações de hover neste símbolo.".into());
                    } else {
                        self.lsp_hover_text = Some(markdown);
                    }
                }
                LspEvent::CompletionResult { items } => {
                    if items.is_empty() {
                        self.lsp_completions.clear();
                        self.editor_notice = Some("Nenhuma sugestão de autocomplete.".into());
                    } else {
                        self.lsp_completions = items;
                        self.lsp_completion_selected = 0;
                    }
                }
                LspEvent::RenameResult { edits } => {
                    self.lsp_rename_open = false;
                    if edits.is_empty() {
                        self.editor_notice = Some("Nenhuma ocorrência renomeada pelo LSP.".into());
                    } else {
                        let mut files_touched = 0usize;
                        let mut total_edits = 0usize;
                        for fe in edits {
                            total_edits += fe.edits.len();
                            if let Some(tab) = self.editor_tabs.iter_mut().find(|t| t.path == fe.path) {
                                let updated = crate::lsp::apply_lsp_text_edits(&tab.content.text(), &fe.edits);
                                tab.content = text_editor::Content::with_text(&updated);
                                tab.dirty = true;
                                tab.lsp_version += 1;
                                files_touched += 1;
                            } else if let Ok(raw) = std::fs::read_to_string(&fe.path) {
                                let updated = crate::lsp::apply_lsp_text_edits(&raw, &fe.edits);
                                if std::fs::write(&fe.path, updated).is_ok() {
                                    files_touched += 1;
                                }
                            }
                        }
                        self.editor_notice = Some(format!(
                            "Renomeado: {} edição(ões) em {} arquivo(s).",
                            total_edits, files_touched
                        ));
                    }
                }
                LspEvent::RequestError(err) => {
                    self.editor_notice = Some(format!("Erro LSP: {}", err));
                }
            },
            Message::LspRequestDefinition => {
                if let Some((root, kind, path, line, character)) = self.active_editor_lsp_pos() {
                    self.send_lsp(LspCommand::Definition { root, kind, path, line, character });
                } else {
                    self.editor_notice = Some("LSP indisponível para este arquivo.".into());
                }
            }
            Message::LspRequestHover => {
                if let Some((root, kind, path, line, character)) = self.active_editor_lsp_pos() {
                    self.send_lsp(LspCommand::Hover { root, kind, path, line, character });
                } else {
                    self.editor_notice = Some("LSP indisponível para este arquivo.".into());
                }
            }
            Message::LspRequestCompletion => {
                if let Some((root, kind, path, line, character)) = self.active_editor_lsp_pos() {
                    self.send_lsp(LspCommand::Completion { root, kind, path, line, character });
                } else {
                    self.editor_notice = Some("LSP indisponível para este arquivo.".into());
                }
            }
            Message::LspAcceptCompletion(idx) => {
                if let Some(item) = self.lsp_completions.get(idx).cloned() {
                    let active_id = self.active_editor_tab;
                    if let Some(tab) = active_id.and_then(|id| self.editor_tabs.iter_mut().find(|t| t.id == id)) {
                        tab.content.perform(text_editor::Action::Edit(text_editor::Edit::Paste(
                            std::sync::Arc::new(item.insert_text),
                        )));
                        tab.dirty = true;
                        tab.lsp_version += 1;
                        if self.lsp_enabled {
                            if let Some(kind) = kind_for_path(&tab.path) {
                                let cmd = LspCommand::DidChange {
                                    root: tab.lsp_root.clone(),
                                    kind,
                                    path: tab.path.clone(),
                                    version: tab.lsp_version,
                                    text: tab.content.text(),
                                };
                                self.send_lsp(cmd);
                            }
                        }
                    }
                }
                self.lsp_completions.clear();
                self.lsp_completion_selected = 0;
            }
            Message::LspDismissPopups => {
                self.lsp_hover_text = None;
                self.lsp_completions.clear();
                self.lsp_completion_selected = 0;
                self.lsp_rename_open = false;
            }
            Message::LspOpenRename => {
                if self.active_editor_lsp_pos().is_some() {
                    self.lsp_rename_open = true;
                    self.lsp_rename_input.clear();
                } else {
                    self.editor_notice = Some("LSP indisponível para renomear neste arquivo.".into());
                }
            }
            Message::LspRenameInputChanged(val) => {
                self.lsp_rename_input = val;
            }
            Message::LspSubmitRename => {
                let new_name = self.lsp_rename_input.trim().to_string();
                if new_name.is_empty() {
                    self.lsp_rename_open = false;
                } else if let Some((root, kind, path, line, character)) = self.active_editor_lsp_pos() {
                    self.send_lsp(LspCommand::Rename {
                        root,
                        kind,
                        path,
                        line,
                        character,
                        new_name,
                    });
                }
            }
            Message::ToggleLspEnabled => {
                self.lsp_enabled = !self.lsp_enabled;
                if !self.lsp_enabled {
                    self.send_lsp(LspCommand::ShutdownAll);
                    self.lsp_statuses.clear();
                    self.lsp_diagnostics.clear();
                } else {
                    let open_tabs: Vec<(PathBuf, PathBuf, i32, String)> = self
                        .editor_tabs
                        .iter()
                        .map(|t| {
                            (
                                t.lsp_root.clone(),
                                t.path.clone(),
                                t.lsp_version,
                                t.content.text(),
                            )
                        })
                        .collect();
                    for (lsp_root, path, version, text) in open_tabs {
                        if let Some(kind) = kind_for_path(&path) {
                            let lang = language_id_for_path(&path).to_string();
                            self.send_lsp(LspCommand::DidOpen {
                                root: lsp_root,
                                kind,
                                path,
                                language_id: lang,
                                version,
                                text,
                            });
                        }
                    }
                }
                self.persist_state();
                return self.trigger_page_scan();
            }
            Message::ToggleEditorProblems => {
                self.editor_problems_open = !self.editor_problems_open;
            }
            Message::FixDiagnosticWithAgent(path, diag) => {
                let root = self.active_cwd();
                let rel = path
                    .strip_prefix(&root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let snippet = extract_lines_around(&path, diag.line as usize, 3);
                let prompt = if snippet.is_empty() {
                    format!(
                        "Corrija este diagnóstico LSP em `{}:{}:{}`:\n{}",
                        rel, diag.line, diag.col, diag.message
                    )
                } else {
                    format!(
                        "Corrija este diagnóstico LSP em `{}:{}:{}`:\n{}\n\nTrecho ao redor da linha {}:\n```\n{}\n```",
                        rel, diag.line, diag.col, diag.message, diag.line, snippet
                    )
                };
                self.composer_input = prompt;
                self.page = Page::Conversation;
                return self.handle_send_prompt();
            }
            Message::OpenNewMcpForm => {
                self.mcp_form_open = true;
                self.mcp_editing_id = None;
                self.mcp_name_input.clear();
                self.mcp_transport_is_http = false;
                self.mcp_command_input.clear();
                self.mcp_args_input.clear();
                self.mcp_url_input.clear();
                self.mcp_kv_input.clear();
                self.mcp_error = None;
            }
            Message::EditMcpServer(id) => {
                if let Some(srv) = self.mcp_servers.iter().find(|s| s.id == id).cloned() {
                    self.mcp_form_open = true;
                    self.mcp_editing_id = Some(srv.id);
                    self.mcp_name_input = srv.name;
                    self.mcp_error = None;
                    match srv.transport {
                        McpTransport::Stdio { command, args, env } => {
                            self.mcp_transport_is_http = false;
                            self.mcp_command_input = command;
                            self.mcp_args_input = join_args(&args);
                            self.mcp_url_input.clear();
                            self.mcp_kv_input = format_kv_lines(&env);
                        }
                        McpTransport::Http { url, headers } => {
                            self.mcp_transport_is_http = true;
                            self.mcp_command_input.clear();
                            self.mcp_args_input.clear();
                            self.mcp_url_input = url;
                            self.mcp_kv_input = format_kv_lines(&headers);
                        }
                    }
                }
            }
            Message::CancelMcpForm => {
                self.mcp_form_open = false;
                self.mcp_editing_id = None;
                self.mcp_error = None;
            }
            Message::McpNameChanged(v) => {
                self.mcp_name_input = v;
                self.mcp_error = None;
            }
            Message::McpTransportChanged(is_http) => {
                self.mcp_transport_is_http = is_http;
                self.mcp_error = None;
            }
            Message::McpCommandChanged(v) => {
                self.mcp_command_input = v;
                self.mcp_error = None;
            }
            Message::McpArgsChanged(v) => {
                self.mcp_args_input = v;
            }
            Message::McpUrlChanged(v) => {
                self.mcp_url_input = v;
                self.mcp_error = None;
            }
            Message::McpKvChanged(v) => {
                self.mcp_kv_input = v;
            }
            Message::SaveMcpServer => {
                let transport = if self.mcp_transport_is_http {
                    McpTransport::Http {
                        url: self.mcp_url_input.trim().to_string(),
                        headers: parse_kv_lines(&self.mcp_kv_input),
                    }
                } else {
                    McpTransport::Stdio {
                        command: self.mcp_command_input.trim().to_string(),
                        args: split_args(&self.mcp_args_input),
                        env: parse_kv_lines(&self.mcp_kv_input),
                    }
                };
                let existing_enabled = self
                    .mcp_editing_id
                    .and_then(|eid| self.mcp_servers.iter().find(|s| s.id == eid).map(|s| s.enabled))
                    .unwrap_or(true);
                let id = self.mcp_editing_id.unwrap_or_else(|| self.alloc_id());
                let cfg = McpServerConfig {
                    id,
                    name: self.mcp_name_input.trim().to_string(),
                    enabled: existing_enabled,
                    transport,
                };
                if let Err(err) = validate_server(&cfg) {
                    self.mcp_error = Some(err);
                } else {
                    if let Some(slot) = self.mcp_servers.iter_mut().find(|s| s.id == id) {
                        *slot = cfg;
                    } else {
                        self.mcp_servers.push(cfg);
                    }
                    self.mcp_form_open = false;
                    self.mcp_editing_id = None;
                    self.mcp_error = None;
                    self.persist_state();
                }
            }
            Message::ToggleMcpServer(id) => {
                if let Some(srv) = self.mcp_servers.iter_mut().find(|s| s.id == id) {
                    srv.enabled = !srv.enabled;
                    self.persist_state();
                }
            }
            Message::DeleteMcpServer(id) => {
                let before = self.mcp_servers.len();
                self.mcp_servers.retain(|s| s.id != id);
                if self.mcp_editing_id == Some(id) {
                    self.mcp_form_open = false;
                    self.mcp_editing_id = None;
                }
                if self.mcp_servers.len() != before {
                    self.persist_state();
                }
            }
            Message::BrowserUrlChanged(u) => {
                self.browser_url = u;
                self.browser_error = None;
            }
            Message::OpenExternalUrl => {
                let raw = self.browser_url.trim().to_string();
                if let Ok(url) = crate::browser::normalize_url(&raw) {
                    open_in_browser(&url);
                }
            }
            Message::CaptureBrowserPreview => {
                let url = self.browser_url.clone();
                self.browser_loading = true;
                self.browser_error = None;
                return Task::perform(
                    crate::browser::capture_page_preview(url),
                    Message::BrowserPreviewLoaded,
                );
            }
            Message::BrowserPreviewLoaded(res) => {
                self.browser_loading = false;
                match res {
                    Ok(cap) => {
                        let handle = Handle::from_bytes(cap.png_bytes.clone());
                        self.browser_url = cap.url.clone();
                        self.browser_preview_url = Some(cap.url.clone());
                        self.browser_preview_handle = Some(handle);
                        self.browser_preview_png = Some(cap.png_bytes);
                        self.browser_error = None;
                        self.browser_history.retain(|u| u != &cap.url);
                        self.browser_history.insert(0, cap.url);
                        self.browser_history.truncate(8);
                    }
                    Err(e) => {
                        self.browser_error = Some(e);
                    }
                }
            }
            Message::AttachBrowserPreviewToChat => {
                if let Some(bytes) = self.browser_preview_png.clone() {
                    let id = self.alloc_id();
                    let label = self
                        .browser_preview_url
                        .as_deref()
                        .unwrap_or("preview")
                        .replace("https://", "")
                        .replace("http://", "");
                    let short: String = label.chars().take(24).collect();
                    let name = format!("preview-{}.png", short.replace('/', "_"));
                    let handle = Handle::from_bytes(bytes.clone());
                    self.composer_images.push(AttachedImage {
                        id,
                        name,
                        mime_type: "image/png".into(),
                        bytes,
                        handle,
                    });
                    self.page = Page::Conversation;
                    self.composer_notice = Some("Preview do navegador anexado ao chat.".into());
                }
            }
            Message::SelectBrowserHistory(url) => {
                self.browser_url = url;
                return self.update(Message::CaptureBrowserPreview);
            }
            Message::ToggleSkillForm => {
                self.skill_form_open = !self.skill_form_open;
                self.skill_notice = None;
            }
            Message::SkillNameChanged(v) => {
                self.skill_name_input = v;
                self.skill_notice = None;
            }
            Message::SkillDescChanged(v) => {
                self.skill_desc_input = v;
                self.skill_notice = None;
            }
            Message::CreateSkillFile => {
                let raw_name = self.skill_name_input.trim();
                let slug: String = raw_name
                    .to_ascii_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect::<String>()
                    .trim_matches('-')
                    .to_string();
                if slug.is_empty() {
                    self.skill_notice = Some("Informe um nome válido para a skill.".into());
                    return Task::none();
                }
                let desc = self.skill_desc_input.trim();
                let desc = if desc.is_empty() {
                    "Instruções personalizadas para o agente."
                } else {
                    desc
                };
                let skill_dir = self.active_cwd().join(".agents").join("skills").join(&slug);
                let skill_file = skill_dir.join("SKILL.md");
                if let Err(e) = std::fs::create_dir_all(&skill_dir) {
                    self.skill_notice = Some(format!("Erro ao criar pasta da skill: {}", e));
                    return Task::none();
                }
                let content = format!(
                    "---\nname: {}\ndescription: {}\n---\n\n# {}\n\nDescreva aqui o passo a passo, regras e critérios de validação desta skill.\n",
                    slug, desc, raw_name
                );
                if let Err(e) = std::fs::write(&skill_file, content) {
                    self.skill_notice = Some(format!("Erro ao gravar SKILL.md: {}", e));
                    return Task::none();
                }
                self.skill_form_open = false;
                self.skill_name_input.clear();
                self.skill_desc_input.clear();
                self.skill_notice = Some(format!("Skill '{}' criada em .agents/skills/{}/SKILL.md", slug, slug));
                let cwd = self.active_cwd();
                let (wf, docs, lsp_det) = scan_page_assets(&cwd);
                self.cached_workflow_files = wf;
                self.cached_customization_docs = docs;
                self.cached_lsp_detected = lsp_det;
                self.open_file_in_editor(skill_file, Some(1));
            }
            Message::CreateAgentsMdFile => {
                let target = self.active_cwd().join("AGENTS.md");
                if !target.exists() {
                    let template = "# AGENTS.md\n\n## Regras do Projeto\n- Descreva padrões de código, comandos de teste e restrições obrigatórias.\n";
                    if let Err(e) = std::fs::write(&target, template) {
                        self.skill_notice = Some(format!("Erro ao criar AGENTS.md: {}", e));
                        return Task::none();
                    }
                    let cwd = self.active_cwd();
                    let (wf, docs, lsp_det) = scan_page_assets(&cwd);
                    self.cached_workflow_files = wf;
                    self.cached_customization_docs = docs;
                    self.cached_lsp_detected = lsp_det;
                }
                self.open_file_in_editor(target, Some(1));
            }
            Message::UseCustomizationInChat(rel) => {
                self.page = Page::Conversation;
                if !self.composer_input.is_empty() && !self.composer_input.ends_with(' ') {
                    self.composer_input.push(' ');
                }
                self.composer_input.push_str(&format!("Siga as instruções de `{}`: ", rel));
            }
            Message::SetCustomizationFilter(filter) => {
                self.customization_filter = filter;
            }
            Message::CustomizationSearchChanged(q) => {
                self.customization_search = q;
            }
            Message::ToggleGitHistory => {
                self.git_history_open = !self.git_history_open;
                if self.git_history_open {
                    let cwd = self.active_cwd();
                    return Task::perform(load_git_history(cwd), Message::GitHistoryLoaded);
                } else {
                    self.git_commit_diff = None;
                }
            }
            Message::GitHistoryLoaded(items) => {
                self.git_history = items;
            }
            Message::InspectGitCommit(hash) => {
                let cwd = self.active_cwd();
                let h = hash.clone();
                return Task::perform(load_git_commit_diff(cwd, hash), move |res| {
                    Message::GitCommitDiffLoaded(h.clone(), res)
                });
            }
            Message::GitCommitDiffLoaded(hash, res) => match res {
                Ok(diff) => {
                    self.git_commit_diff = Some((hash, diff));
                }
                Err(e) => {
                    self.git_action_notice = Some(e);
                }
            },
            Message::CloseGitCommitDiff => {
                self.git_commit_diff = None;
            }
            Message::SchedulerTick => {
                let now = Local::now();
                let due_ids: Vec<usize> = self
                    .scheduled_tasks
                    .iter()
                    .filter(|t| is_due(t, now))
                    .map(|t| t.id)
                    .collect();
                let mut tasks = Vec::new();
                for tid in due_ids {
                    tasks.push(self.trigger_scheduled_task(tid, now));
                }
                if !tasks.is_empty() {
                    return Task::batch(tasks);
                }
            }
            Message::OpenNewCronForm => {
                self.cron_form_open = true;
                self.cron_name_input.clear();
                self.cron_expr_input = "0 9 * * 1-5".into();
                self.cron_prompt_input.clear();
                self.cron_error = None;
            }
            Message::CancelCronForm => {
                self.cron_form_open = false;
                self.cron_error = None;
            }
            Message::CronNameChanged(v) => {
                self.cron_name_input = v;
                self.cron_error = None;
            }
            Message::CronExprChanged(v) => {
                self.cron_expr_input = v;
                self.cron_error = None;
            }
            Message::CronPromptChanged(v) => {
                self.cron_prompt_input = v;
                self.cron_error = None;
            }
            Message::CronPresetSelected(expr) => {
                self.cron_expr_input = expr;
                self.cron_error = None;
            }
            Message::CronSave => {
                let id = self.alloc_id();
                let task = ScheduledTask {
                    id,
                    name: self.cron_name_input.trim().to_string(),
                    project_id: self.active_project_id,
                    prompt: self.cron_prompt_input.trim().to_string(),
                    cron_expr: self.cron_expr_input.trim().to_string(),
                    mode: self.mode.acp_id().to_string(),
                    enabled: true,
                    last_run: None,
                    last_status: None,
                    last_conversation_id: None,
                    last_triggered_minute: None,
                };
                match validate_task(&task) {
                    Ok(()) => {
                        self.scheduled_tasks.push(task);
                        self.cron_form_open = false;
                        self.cron_error = None;
                        self.persist_state();
                    }
                    Err(e) => {
                        self.cron_error = Some(e);
                    }
                }
            }
            Message::ToggleScheduledTask(id) => {
                if let Some(t) = self.scheduled_tasks.iter_mut().find(|t| t.id == id) {
                    t.enabled = !t.enabled;
                    self.persist_state();
                }
            }
            Message::DeleteScheduledTask(id) => {
                let before = self.scheduled_tasks.len();
                self.scheduled_tasks.retain(|t| t.id != id);
                if self.scheduled_tasks.len() != before {
                    self.persist_state();
                }
            }
            Message::RunScheduledTaskNow(id) => {
                return self.trigger_scheduled_task(id, Local::now());
            }
            Message::SelectProvider(prov) => {
                self.active_provider = prov;
            }
            Message::RefreshProviders => {
                self.detected_providers = detect_installed_providers();
            }
            Message::Control(crate::control::ControlEvent::Request(slot)) => {
                let req = slot.lock().ok().and_then(|mut g| g.take());
                if let Some(req) = req {
                    return self.handle_control_request(req);
                }
            }
        }
        Task::none()
    }

    fn handle_control_request(&mut self, req: crate::control::ControlRequest) -> Task<Message> {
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
                    if let Some(conv_id) = req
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
                            let _ = self.switch_to_conversation(conv_id, true);
                        }
                    }
                    self.page = Page::Conversation;
                    self.close_all_overlays();
                    self.composer_input = prompt.to_string();
                    task = self.handle_send_prompt();
                    let cid = self.active_conversation_id;
                    let running = self.runtimes.get(&cid).is_some_and(|r| r.running);
                    Ok(json!({
                        "conversation_id": cid,
                        "running": running,
                        "sent": true,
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
                        self.open_file_in_editor(resolved.clone(), line);
                        Ok(json!({
                            "opened": resolved.to_string_lossy(),
                            "line": line,
                            "active_editor_tab": self.active_editor_tab,
                        }))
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

    fn normalize_model_selection(&mut self) {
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

    fn abort_inflight_turns_for_worker(&mut self, worker_key: &str, reason: &str) {
        let target_cids: Vec<usize> = self
            .conversations
            .iter()
            .filter(|c| self.worker_key_for_conv(c.id) == worker_key)
            .map(|c| c.id)
            .collect();

        let mut changed = false;
        for cid in target_cids {
            let mut target_msg_id = None;
            let mut elapsed = 0.01f32;
            if let Some(rt) = self.runtimes.get_mut(&cid) {
                elapsed = rt
                    .turn_started
                    .take()
                    .map(|t| t.elapsed().as_secs_f32())
                    .unwrap_or(0.01);
                target_msg_id = rt.active_agent_msg_id.take();
                rt.running = false;
                rt.cancel_requested = false;
                rt.pending_permission = None;
                rt.queued_prompt = None;
            }
            if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == cid) {
                for msg in &mut conv.messages {
                    if msg.streaming || target_msg_id == Some(msg.id) {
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
                }
                if changed {
                    conv.updated_at = Some(Local::now().timestamp());
                }
            }
        }
        if changed {
            self.persist_state();
        }
    }

    fn handle_acp_event(&mut self, ev: AcpEvent) -> Task<Message> {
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
                self.acp_supports_image = supports_image;
                self.acp_supports_embedded_context = supports_embedded_context;
                self.acp_mcp_capabilities = mcp_capabilities;
                self.loaded_sessions.retain(|(wk, _)| wk != &worker_key);
                if worker_key == MAIN_WORKER {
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
                    msg.text.push_str(&text);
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
                let can_auto = !request.is_question
                    && request.warning.is_none()
                    && matches!(self.mode, Mode::Auto | Mode::AcceptEdits);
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
                if let Some(conv) = self
                    .conversations
                    .iter()
                    .find(|c| c.agy_conversation_id.as_deref() == Some(&request.session_id))
                {
                    let rt = self.runtimes.entry(conv.id).or_default();
                    rt.pending_permission = Some(request);
                } else {
                    let rt = self
                        .runtimes
                        .entry(self.active_conversation_id)
                        .or_default();
                    rt.pending_permission = Some(request);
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
                }
                let next_queued = if let Some(cid) = cid_opt {
                    let next = {
                        let rt = self.runtimes.entry(cid).or_default();
                        rt.running = false;
                        rt.active_agent_msg_id = None;
                        rt.pending_permission = None;
                        if succeeded {
                            rt.queued_prompts.pop_front().map(|p| (cid, p))
                        } else {
                            None
                        }
                    };
                    if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == cid) {
                        conv.updated_at = Some(Local::now().timestamp());
                    }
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

    fn find_streaming_agent_msg_mut(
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

    fn create_new_conversation(&mut self, proj_id: usize) -> usize {
        let id = self.alloc_id();
        let now = Local::now();
        let conv = Conversation {
            id,
            project_id: proj_id,
            agy_conversation_id: None,
            worktree_path: None,
            worktree_branch: None,
            title: "Nova conversa".into(),
            created: now,
            updated_at: Some(now.timestamp()),
            pinned: false,
            messages: Vec::new(),
            artifacts: Vec::new(),
            active_artifact: None,
        };
        self.conversations.insert(0, conv);
        self.active_conversation_id = id;
        id
    }

    fn trigger_review_refresh(&mut self) -> Task<Message> {
        let conv_id = self.active_conversation_id;
        let cwd = self.active_cwd();
        self.review = Review::Loading;
        load_git_review_task(conv_id, cwd)
    }

    fn trigger_scheduled_task(&mut self, task_id: usize, now: DateTime<Local>) -> Task<Message> {
        let Some(task_clone) = self.scheduled_tasks.iter().find(|t| t.id == task_id).cloned() else {
            return Task::none();
        };
        let target_proj_id = if self.projects.iter().any(|p| p.id == task_clone.project_id) {
            task_clone.project_id
        } else {
            self.active_project_id
        };
        if target_proj_id == 0 {
            return Task::none();
        }
        self.active_project_id = target_proj_id;
        let conv_id = self.alloc_id();
        let conv = Conversation {
            id: conv_id,
            project_id: target_proj_id,
            agy_conversation_id: None,
            worktree_path: None,
            worktree_branch: None,
            title: format!("[Cron] {}", task_clone.name),
            created: now,
            updated_at: Some(now.timestamp()),
            pinned: false,
            messages: Vec::new(),
            artifacts: Vec::new(),
            active_artifact: None,
        };
        self.conversations.insert(0, conv);
        self.active_conversation_id = conv_id;

        if let Some(slot) = self.scheduled_tasks.iter_mut().find(|t| t.id == task_id) {
            slot.last_run = Some(now.format("%d/%m %H:%M").to_string());
            slot.last_triggered_minute = Some(minute_key(now));
            slot.last_status = Some("Disparado".into());
            slot.last_conversation_id = Some(conv_id);
        }
        self.persist_state();

        self.page = Page::Conversation;
        self.composer_input = task_clone.prompt;
        self.handle_send_prompt()
    }

    fn handle_send_prompt(&mut self) -> Task<Message> {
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

    fn dispatch_prompt_for_conv(
        &mut self,
        conv_id: usize,
        raw_prompt: String,
        images: Vec<AttachedImage>,
        mentions: Vec<MentionTarget>,
    ) -> Task<Message> {
        if self.runtimes.get(&conv_id).is_some_and(|r| r.running) {
            return Task::none();
        }
        let raw_prompt = raw_prompt.trim().to_string();
        if raw_prompt.is_empty() && images.is_empty() {
            return Task::none();
        }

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
                }
                self.persist_state();
                self.ensure_session_for_conv(conv_id);
                return Task::none();
            }

            if raw_prompt.eq_ignore_ascii_case("/plan") {
                self.mode = Mode::Plan;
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
                self.composer_notice = Some("Modo alterado para Planejar.".into());
                self.persist_state();
                return Task::none();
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
            let mode = self.mode;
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
        let mode = self.mode;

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
        self.persist_state();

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
            self.ensure_session_for_conv(conv_id);
        }

        Task::none()
    }

    fn run_local_workspace_scan(&mut self, prompt: String) -> Task<Message> {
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

        self.panel_open = true;
        self.panel_tab = PanelTab::Summary;
        self.rebuild_tree();
        self.persist_state();
        self.trigger_review_refresh()
    }
}

fn handle_panel_drag_event(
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

fn handle_shortcut(key: Key, modifiers: Modifiers) -> Option<Message> {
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
        Key::Named(Named::ArrowUp) if !modifiers.control() && !modifiers.alt() => {
            return Some(Message::PopupUp);
        }
        Key::Named(Named::ArrowDown) if !modifiers.control() && !modifiers.alt() => {
            return Some(Message::PopupDown);
        }
        Key::Named(Named::Tab) if !modifiers.control() && !modifiers.alt() => {
            return Some(Message::PopupAccept);
        }
        _ => {}
    }
    if modifiers.control() && !modifiers.alt() {
        if let Key::Character(c) = key {
            return match (c.to_ascii_lowercase().as_str(), modifiers.shift()) {
                ("s", false) => Some(Message::SaveActiveEditorTab),
                ("p", false) => Some(Message::ToggleQuickOpen),
                ("f", true) => Some(Message::ToggleTextSearch),
                ("k", false) => Some(Message::LspRequestHover),
                ("n", false) => Some(Message::NewConversation),
                ("b", false) => Some(Message::ToggleSidebar),
                ("v", true) => Some(Message::PasteImageFromClipboard),
                _ => None,
            };
        }
    }
    None
}

fn read_file_bounded(path: &Path, max_bytes: usize) -> std::io::Result<(Vec<u8>, u64)> {
    let file = std::fs::File::open(path)?;
    let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut buf = Vec::with_capacity(max_bytes.min(total_len as usize));
    file.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok((buf, total_len))
}

async fn load_git_history(cwd: PathBuf) -> Vec<GitCommitSummary> {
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

async fn load_git_commit_diff(cwd: PathBuf, hash: String) -> Result<String, String> {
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

fn load_or_backup_state(state_path: &Path) -> Option<PersistedState> {
    match load_state_from(state_path) {
        Ok(saved) => Some(saved),
        Err(_) => {
            if state_path.exists() {
                let mut bak_os = state_path.as_os_str().to_os_string();
                bak_os.push(".bak");
                let bak_path = PathBuf::from(bak_os);
                let _ = std::fs::copy(state_path, &bak_path);
            }
            None
        }
    }
}

fn parse_file_uri(uri: &str) -> Option<PathBuf> {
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

pub fn scan_page_assets(
    root: &Path,
) -> (
    Vec<(String, PathBuf)>,
    Vec<CustomizationItem>,
    Vec<(LspKind, bool)>,
) {
    let home = default_user_home();
    scan_page_assets_with_home(root, home.as_deref())
}

pub fn scan_page_assets_with_home(
    root: &Path,
    user_home: Option<&Path>,
) -> (
    Vec<(String, PathBuf)>,
    Vec<CustomizationItem>,
    Vec<(LspKind, bool)>,
) {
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

fn canonical_dedup_key(path: &Path) -> PathBuf {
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

fn push_unique_customization(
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

fn scan_rules_dir(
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

fn scan_skills_dir(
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

fn read_skill_frontmatter(path: &Path) -> (Option<String>, Option<String>) {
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

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", prefix.trim_end())
    } else {
        prefix
    }
}

fn scan_candidate_files(root: &Path, rels: &[&str]) -> Vec<(String, PathBuf)> {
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

fn extract_lines_around(path: &Path, line_1based: usize, radius: usize) -> String {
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

fn parse_rfc3339_local(s: &str) -> DateTime<Local> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Local))
        .unwrap_or_else(|_| Local::now())
}

fn move_cursor_to_line(content: &mut text_editor::Content, line_no_1based: usize) {
    content.perform(text_editor::Action::Move(text_editor::Motion::DocumentStart));
    for _ in 0..line_no_1based.saturating_sub(1) {
        content.perform(text_editor::Action::Move(text_editor::Motion::Down));
    }
}

fn open_in_browser(url: &str) {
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

fn fetch_models_task() -> Task<Message> {
    Task::perform(fetch_models(), Message::ModelsLoaded)
}

fn fetch_usage_task() -> Task<Message> {
    Task::perform(fetch_usage(), Message::UsageLoaded)
}

fn run_git_action_task(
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

fn load_git_review_task(conv_id: usize, dir: PathBuf) -> Task<Message> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::{PendingPermission, PermissionOption, SessionBootstrap};
    use crate::agy::AgyModel;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static STATE_TEST_CTR: AtomicUsize = AtomicUsize::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let id = STATE_TEST_CTR.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "tucano_state_test_{label}_{}_{}_{}",
                std::process::id(),
                nanos,
                id
            ));
            std::fs::create_dir_all(&path).expect("create test dir");
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn test_app(dir: &Path) -> TucanoApp {
        let state_path = dir.join("state.json");
        let (mut app, _) = TucanoApp::from_state_path(state_path);
        let proj_dir = dir.join("proj");
        std::fs::create_dir_all(&proj_dir).expect("create proj dir");
        app.projects = vec![Project {
            id: 1,
            name: "Proj1".into(),
            path: proj_dir.clone(),
            expanded: true,
        }];
        app.active_project_id = 1;
        let now = Local::now();
        app.conversations = vec![Conversation {
            id: 1,
            project_id: 1,
            agy_conversation_id: None,
            worktree_path: None,
            worktree_branch: None,
            title: "Conversa 1".into(),
            created: now,
            updated_at: Some(now.timestamp()),
            pinned: false,
            messages: Vec::new(),
            artifacts: Vec::new(),
            active_artifact: None,
        }];
        app.active_conversation_id = 1;
        app.nav_history = vec![1];
        app.nav_index = 0;
        app.current_dir = proj_dir;
        app
    }

    #[test]
    fn clear_resets_context_and_persists_state() {
        let td = TestDir::new("clear");
        let mut app = test_app(&td.path);
        app.conversations[0].agy_conversation_id = Some("sid-1".into());
        app.conversations[0].title = "Tópico antigo".into();
        app.conversations[0].messages.push(ChatMessage {
            id: 100,
            role: Role::User,
            mode: Mode::Auto,
            text: "Oi".into(),
            attachments: Vec::new(),
            work: None,
            artifact_id: None,
            created: Local::now(),
            streaming: false,
        });
        app.loaded_sessions
            .insert((MAIN_WORKER.into(), "sid-1".into()));
        app.runtimes.insert(
            1,
            ConvRuntime {
                running: false,
                context_used: 4096,
                context_size: 32000,
                ..Default::default()
            },
        );
        app.persist_state();

        app.composer_input = "/clear".into();
        let _ = app.update(Message::SendPrompt);

        let conv = app.active_conversation().expect("active conv");
        assert!(conv.messages.is_empty());
        assert_eq!(conv.agy_conversation_id, None);
        assert_eq!(conv.title, "Nova conversa");
        assert_eq!(app.active_context(), (0, 0));
        assert!(!app
            .loaded_sessions
            .contains(&(MAIN_WORKER.into(), "sid-1".into())));

        let reloaded = load_state_from(&app.state_path).expect("persisted state exists");
        assert!(reloaded.conversations[0].messages.is_empty());
        assert_eq!(reloaded.conversations[0].agy_conversation_id, None);
    }

    #[test]
    fn reconnecting_error_and_cancel_turn_cleanup_runtimes_and_streaming() {
        let td = TestDir::new("cleanup");
        let mut app = test_app(&td.path);
        app.acp_connected = true;
        let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);

        // Conversation 1 (MAIN_WORKER) streaming, then user switches to Conversation 2 (worktree)
        let wt_dir = td.path.join("wt2");
        std::fs::create_dir_all(&wt_dir).unwrap();
        let wt_now = Local::now();
        app.conversations.push(Conversation {
            id: 2,
            project_id: 1,
            agy_conversation_id: Some("sid-wt2".into()),
            worktree_path: Some(wt_dir),
            worktree_branch: Some("tucano/wt2".into()),
            title: "WT 2".into(),
            created: wt_now,
            updated_at: Some(wt_now.timestamp()),
            pinned: false,
            messages: Vec::new(),
            artifacts: Vec::new(),
            active_artifact: None,
        });
        app.conversations[0].agy_conversation_id = Some("sid-1".into());
        app.conversations[0].messages.push(ChatMessage {
            id: 50,
            role: Role::Agent,
            mode: Mode::Auto,
            text: "parcial".into(),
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
            created: Local::now(),
            streaming: true,
        });
        app.loaded_sessions
            .insert((MAIN_WORKER.into(), "sid-1".into()));
        app.loaded_sessions
            .insert((worktree_worker_key(2), "sid-wt2".into()));
        app.runtimes.insert(
            1,
            ConvRuntime {
                running: true,
                turn_started: Some(Instant::now()),
                active_agent_msg_id: Some(50),
                pending_permission: Some(PendingPermission {
                    rpc_id: 9,
                    session_id: "sid-1".into(),
                    title: "Permitir?".into(),
                    is_question: false,
                    warning: None,
                    options: vec![PermissionOption {
                        option_id: "ok".into(),
                        name: "Sim".into(),
                        kind: "allow".into(),
                        warning: None,
                    }],
                }),
                queued_prompt: Some(PromptPayload {
                    text: "pendente".into(),
                    images: Vec::new(),
                    resources: Vec::new(),
                }),
                context_used: 10,
                context_size: 100,
                ..Default::default()
            },
        );
        app.active_conversation_id = 2;

        // Reconnecting on MAIN_WORKER should abort conv 1 without dropping wt-2's loaded session
        let _ = app.update(Message::Acp(AcpEvent::Reconnecting {
            worker_key: MAIN_WORKER.into(),
            attempt: 1,
        }));
        let rt1 = app.runtimes.get(&1).unwrap();
        assert!(!rt1.running);
        assert!(rt1.active_agent_msg_id.is_none());
        assert!(rt1.pending_permission.is_none());
        assert!(rt1.queued_prompt.is_none());
        assert!(!app.conversations[0].messages[0].streaming);
        assert!(!app
            .loaded_sessions
            .contains(&(MAIN_WORKER.into(), "sid-1".into())));
        assert!(app
            .loaded_sessions
            .contains(&(worktree_worker_key(2), "sid-wt2".into())));

        // CancelTurn pre-SessionReady clears queued_prompt and finalizes streaming placeholder
        let mut app2 = test_app(&td.path);
        app2.agy_available = true;
        app2.acp_connected = true;
        let (tx2, _rx2) = mpsc::unbounded_channel();
        app2.acp_tx = Some(tx2);
        app2.composer_input = "olá".into();
        let _ = app2.update(Message::SendPrompt);
        assert!(app2.runtimes.get(&1).unwrap().running);
        assert!(app2.runtimes.get(&1).unwrap().queued_prompt.is_some());

        let _ = app2.update(Message::CancelTurn);
        let rt = app2.runtimes.get(&1).unwrap();
        assert!(!rt.running);
        assert!(rt.queued_prompt.is_none());
        assert!(!app2.conversations[0].messages.last().unwrap().streaming);
        assert_eq!(
            app2.conversations[0].messages.last().unwrap().text,
            "Execução cancelada pelo usuário."
        );

        // Drain channel unused warning check
        while acp_rx.try_recv().is_ok() {}
    }

    #[test]
    fn worktree_removed_resets_session_id_and_loaded_sessions() {
        let td = TestDir::new("wt_removed");
        let mut app = test_app(&td.path);
        let wt_dir = td.path.join("wt1");
        std::fs::create_dir_all(&wt_dir).unwrap();
        app.conversations[0].worktree_path = Some(wt_dir);
        app.conversations[0].worktree_branch = Some("tucano/feat".into());
        app.conversations[0].agy_conversation_id = Some("sid-wt".into());
        app.loaded_sessions
            .insert((worktree_worker_key(1), "sid-wt".into()));
        app.loaded_sessions
            .insert((MAIN_WORKER.into(), "sid-wt".into()));

        let _ = app.update(Message::WorktreeRemoved(1, Ok(())));
        assert_eq!(app.conversations[0].worktree_path, None);
        assert_eq!(app.conversations[0].worktree_branch, None);
        assert_eq!(app.conversations[0].agy_conversation_id, None);
        assert!(app.loaded_sessions.is_empty());
    }

    #[test]
    fn pty_event_generation_guard_ignores_stale_exited_and_clears_on_error() {
        let td = TestDir::new("pty_gen");
        let mut app = test_app(&td.path);
        let key = app.active_pty_key();
        app.pty_spawned.insert(key.clone());

        let _ = app.update(Message::Pty(PtyEvent::Spawned {
            key: key.clone(),
            session_id: 2,
        }));
        // Stale Exited from session 1 must be ignored
        let _ = app.update(Message::Pty(PtyEvent::Exited {
            key: key.clone(),
            session_id: 1,
            status: "encerrado".into(),
        }));
        assert!(app.pty_spawned.contains(&key));

        // Stale Output from session 1 must be ignored
        let _ = app.update(Message::Pty(PtyEvent::Output {
            key: key.clone(),
            session_id: 1,
            bytes: b"stale".to_vec(),
        }));
        let buf_text: String = app
            .pty_buffers
            .get(&key)
            .map(|b| {
                b.visible_lines()
                    .iter()
                    .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        assert!(!buf_text.contains("stale"));

        // Current Error removes from pty_spawned
        let _ = app.update(Message::Pty(PtyEvent::Error {
            key: key.clone(),
            session_id: 2,
            message: "Falha ConPTY".into(),
        }));
        assert!(!app.pty_spawned.contains(&key));
        assert_eq!(app.pty_notice.as_deref(), Some("Falha ConPTY"));
    }

    #[test]
    fn close_editor_tab_guards_dirty_edits_and_respects_lsp_enabled() {
        let td = TestDir::new("editor_dirty");
        let mut app = test_app(&td.path);
        let (lsp_tx, mut lsp_rx) = mpsc::unbounded_channel();
        app.lsp_tx = Some(lsp_tx);
        app.lsp_enabled = false;

        let file_path = app.current_dir.join("main.rs");
        std::fs::write(&file_path, "fn main() {}\n").unwrap();
        app.open_file_in_editor(file_path, None);
        let tab_id = app.active_editor_tab.unwrap();
        app.editor_tabs[0].dirty = true;

        let _ = app.update(Message::CloseEditorTab(tab_id));
        assert_eq!(app.confirm_close_tab, Some(tab_id));
        assert_eq!(app.editor_tabs.len(), 1);

        let _ = app.update(Message::CancelCloseEditorTab);
        assert_eq!(app.confirm_close_tab, None);
        assert_eq!(app.editor_tabs.len(), 1);

        let _ = app.update(Message::ConfirmCloseEditorTab(tab_id));
        assert!(app.editor_tabs.is_empty());
        assert_eq!(app.confirm_close_tab, None);
        // lsp_enabled == false -> DidClose must NOT be sent
        assert!(lsp_rx.try_recv().is_err());
    }

    #[test]
    fn popup_accept_and_shortcuts_do_not_collide_with_quick_open() {
        assert!(handle_shortcut(Key::Named(Named::Enter), Modifiers::empty()).is_none());
        assert!(matches!(
            handle_shortcut(Key::Named(Named::Tab), Modifiers::empty()),
            Some(Message::PopupAccept)
        ));

        let td = TestDir::new("popup_collision");
        let mut app = test_app(&td.path);
        let f = app.current_dir.join("demo.rs");
        std::fs::write(&f, "fn demo() {}\n").unwrap();

        app.quick_open = true;
        app.quick_open_results = vec![FileMatch {
            path: f.clone(),
            rel_path: "demo.rs".into(),
            score: 100,
        }];
        app.quick_open_index = 0;
        app.slash_menu_open = true;
        app.slash_results = vec![SLASH_COMMANDS[0]]; // /clear
        app.slash_selected = 0;

        // First PopupAccept opens file & closes quick_open
        let _ = app.update(Message::PopupAccept);
        assert!(!app.quick_open);
        assert_eq!(app.editor_tabs.len(), 1);
        // slash_menu_open still untouched; pressing NewConversation while quick_open was open is guarded
        app.quick_open = true;
        let conv_count = app.conversations.len();
        let _ = app.update(Message::NewConversation);
        assert_eq!(app.conversations.len(), conv_count);
    }

    #[test]
    fn select_project_and_toggle_project_maintain_invariants() {
        let td = TestDir::new("proj_invariants");
        let mut app = test_app(&td.path);
        let p2_dir = td.path.join("proj2");
        std::fs::create_dir_all(&p2_dir).unwrap();
        app.projects.push(Project {
            id: 2,
            name: "Proj2".into(),
            path: p2_dir,
            expanded: false,
        });
        let c2_now = Local::now();
        app.conversations.push(Conversation {
            id: 2,
            project_id: 2,
            agy_conversation_id: None,
            worktree_path: None,
            worktree_branch: None,
            title: "Conversa 2".into(),
            created: c2_now,
            updated_at: Some(c2_now.timestamp()),
            pinned: false,
            messages: Vec::new(),
            artifacts: Vec::new(),
            active_artifact: None,
        });

        // ToggleProject(2) only toggles expanded; active_project_id stays 1
        let _ = app.update(Message::ToggleProject(2));
        assert!(app.projects[1].expanded);
        assert_eq!(app.active_project_id, 1);
        assert_eq!(app.active_conversation_id, 1);

        // SelectProject(2) moves both active_project_id and active_conversation_id
        let _ = app.update(Message::SelectProject(2));
        assert_eq!(app.active_project_id, 2);
        assert_eq!(app.active_conversation_id, 2);
        assert_eq!(app.active_conversation().unwrap().project_id, 2);
    }

    #[test]
    fn scan_page_assets_filters_directories_and_resolves_skill_md() {
        let td = TestDir::new("scan_assets");
        let root = &td.path;
        std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
        std::fs::write(root.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
        std::fs::create_dir_all(root.join(".github/workflows/subdir")).unwrap();
        std::fs::create_dir_all(root.join(".agents/skills/my-skill")).unwrap();
        std::fs::write(
            root.join(".agents/skills/my-skill/SKILL.md"),
            "# Skill\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join(".agents/skills/empty-dir")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "# Agents\n").unwrap();

        let (workflows, docs, lsp) = scan_page_assets_with_home(root, None);
        assert_eq!(workflows.len(), 1);
        assert_eq!(workflows[0].0, ".github/workflows/ci.yml");
        assert!(workflows[0].1.is_file());

        let doc_rels: Vec<&str> = docs.iter().map(|d| d.label.as_str()).collect();
        assert!(doc_rels.contains(&"AGENTS.md"));
        assert!(doc_rels.contains(&".agents/skills/my-skill/SKILL.md"));
        assert!(!doc_rels.iter().any(|r| r.contains("empty-dir")));
        assert!(docs.iter().all(|d| d.path.is_file()));
        assert!(docs.iter().all(|d| d.scope == CustomizationScope::Project));
        assert_eq!(lsp.len(), LspKind::ALL.len());
    }

    #[test]
    fn scan_customizations_discovers_project_and_global_skills_without_duplicates() {
        let td = TestDir::new("scan_global_skills");
        let project = td.path.join("project");
        let home = td.path.join("home");

        // Projeto ativo
        std::fs::create_dir_all(project.join(".agents/skills/local-skill")).unwrap();
        std::fs::write(project.join("AGENTS.md"), "# Regras locais\n").unwrap();
        std::fs::write(
            project.join(".agents/skills/local-skill/SKILL.md"),
            "---\nname: local-skill\ndescription: Skill do projeto ativo\n---\n# Local\n",
        )
        .unwrap();
        std::fs::create_dir_all(project.join(".agents/skills/empty-local")).unwrap();

        // Diretórios globais padrão do usuário
        std::fs::create_dir_all(home.join(".gemini/config/skills/cfg-skill")).unwrap();
        std::fs::create_dir_all(home.join(".gemini/config/skills/no-skill-file")).unwrap();
        std::fs::create_dir_all(home.join(".agents/skills/agent-skill")).unwrap();
        std::fs::create_dir_all(home.join(".gemini/config/plugins/meu-plugin/skills/plug-skill"))
            .unwrap();
        std::fs::write(home.join(".gemini/GEMINI.md"), "# Gemini global\n").unwrap();
        std::fs::write(home.join(".gemini/AGENTS.md"), "# Agents global\n").unwrap();
        std::fs::write(
            home.join(".gemini/config/skills/cfg-skill/SKILL.md"),
            "---\nname: Config Skill\ndescription: Skill global de configuração\n---\n",
        )
        .unwrap();
        std::fs::write(
            home.join(".agents/skills/agent-skill/SKILL.md"),
            "# Sem frontmatter\n",
        )
        .unwrap();
        std::fs::write(
            home.join(".gemini/config/plugins/meu-plugin/skills/plug-skill/SKILL.md"),
            "---\nname: Plugin Skill\ndescription: |\n  Descrição em bloco do plugin\n---\n",
        )
        .unwrap();

        let items = scan_customizations(&project, Some(&home));

        let project_items = filter_customizations(&items, CustomizationFilter::Project, "");
        let global_items = filter_customizations(&items, CustomizationFilter::Global, "");
        assert_eq!(project_items.len(), 2);
        assert_eq!(global_items.len(), 5);
        assert_eq!(items.len(), 7);

        let cfg = global_items
            .iter()
            .find(|i| i.label == "~/.gemini/config/skills/cfg-skill/SKILL.md")
            .expect("cfg-skill");
        assert_eq!(cfg.name, "Config Skill");
        assert_eq!(
            cfg.description.as_deref(),
            Some("Skill global de configuração")
        );
        assert_eq!(cfg.kind, CustomizationKind::Skill);

        let plug = global_items
            .iter()
            .find(|i| i.label == "~/.gemini/config/plugins/meu-plugin/skills/plug-skill/SKILL.md")
            .expect("plug-skill");
        assert_eq!(plug.name, "Plugin Skill");
        assert_eq!(
            plug.description.as_deref(),
            Some("Descrição em bloco do plugin")
        );

        let agent = global_items
            .iter()
            .find(|i| i.label == "~/.agents/skills/agent-skill/SKILL.md")
            .expect("agent-skill");
        assert_eq!(agent.name, "agent-skill");
        assert_eq!(agent.description, None);

        assert!(global_items.iter().any(|i| i.label == "~/.gemini/GEMINI.md" && i.kind == CustomizationKind::Rule));
        assert!(global_items.iter().any(|i| i.label == "~/.gemini/AGENTS.md" && i.kind == CustomizationKind::Rule));
        assert!(!items.iter().any(|i| i.label.contains("no-skill-file") || i.label.contains("empty-local")));

        // Busca textual filtra por nome/descrição/caminho
        let by_desc = filter_customizations(&items, CustomizationFilter::All, "bloco do plugin");
        assert_eq!(by_desc.len(), 1);
        assert_eq!(by_desc[0].name, "Plugin Skill");

        // Deduplicação por caminho canônico quando o workspace aponta para o próprio diretório home
        let overlapped = scan_customizations(&home, Some(&home));
        let agent_hits: Vec<_> = overlapped
            .iter()
            .filter(|i| i.path.ends_with(Path::new("agent-skill").join("SKILL.md")))
            .collect();
        assert_eq!(agent_hits.len(), 1);
        assert_eq!(agent_hits[0].scope, CustomizationScope::Project);
    }

    #[test]
    fn startup_hydration_preserves_missing_paths_and_backs_up_corrupt_state() {
        let td = TestDir::new("hydration");
        let corrupt_path = td.path.join("state.json");
        std::fs::write(&corrupt_path, "{broken json").unwrap();
        let (_app, _) = TucanoApp::from_state_path(corrupt_path.clone());
        let bak_path = td.path.join("state.json.bak");
        assert!(bak_path.exists());
        assert_eq!(std::fs::read_to_string(&bak_path).unwrap(), "{broken json");

        let valid_missing_path = td.path.join("missing_proj_state.json");
        let persisted = PersistedState {
            version: 2,
            theme_mode: "dark".into(),
            mode: "auto".into(),
            selected_family_name: Some("Gemini Neon".into()),
            selected_effort: Some("High".into()),
            lsp_enabled: true,
            panel_width: DEFAULT_PANEL_WIDTH,
            mcp_servers: Vec::new(),
            scheduled_tasks: Vec::new(),
            projects: vec![PersistedProject {
                id: 7,
                name: "Offline".into(),
                path: r"Z:\Definitely\Missing\Drive\Repo".into(),
                expanded: true,
            }],
            active_project_id: 7,
            conversations: vec![PersistedConversation {
                id: 77,
                project_id: 7,
                agy_conversation_id: Some("sid-77".into()),
                worktree_path: None,
                worktree_branch: None,
                title: "Offline Conv".into(),
                created: "2026-12-27T01:00:00Z".into(),
                updated_at: None,
                pinned: false,
                messages: Vec::new(),
            }],
            active_conversation_id: 77,
        };
        save_state_to(&valid_missing_path, &persisted).unwrap();

        let (hydrated, _) = TucanoApp::from_state_path(valid_missing_path);
        assert_eq!(hydrated.projects.len(), 1);
        assert_eq!(hydrated.projects[0].id, 7);
        assert_eq!(hydrated.conversations[0].id, 77);
        assert_eq!(hydrated.active_project_id, 7);
        assert_eq!(hydrated.active_conversation_id, 77);

        // SessionReady preserves preferred family and sends SetConfig
        let mut app_model = hydrated;
        let (tx, mut rx) = mpsc::unbounded_channel();
        app_model.acp_tx = Some(tx);
        let _ = app_model.update(Message::Acp(AcpEvent::SessionReady(SessionBootstrap {
            conv_id: 77,
            session_id: "sid-77".into(),
            models: vec![
                AgyModelFamily {
                    name: "Other".into(),
                    acp_value: "other".into(),
                    variants: vec![AgyModel {
                        id: "other".into(),
                        label: "Other".into(),
                        family: "Other".into(),
                        effort: None,
                    }],
                },
                AgyModelFamily {
                    name: "Gemini Neon".into(),
                    acp_value: "gemini-neon".into(),
                    variants: vec![AgyModel {
                        id: "gn-high".into(),
                        label: "Gemini Neon High".into(),
                        family: "Gemini Neon".into(),
                        effort: Some("High".into()),
                    }],
                },
            ],
            tier_name: None,
        })));
        assert_eq!(app_model.agy_selected_family, 1);
        let mut sent_model_cfg = false;
        while let Ok(cmd) = rx.try_recv() {
            if let AcpCommand::SetConfig {
                config_id, value, ..
            } = cmd
            {
                if config_id == "model" && value == "gemini-neon" {
                    sent_model_cfg = true;
                }
            }
        }
        assert!(sent_model_cfg);
    }

    #[test]
    fn parse_file_uri_handles_percent_encoding_and_unc_paths() {
        let p = parse_file_uri("file:///C:/Meus%20Projetos/a%23b%25c.rs").unwrap();
        assert_eq!(p, PathBuf::from(r"C:\Meus Projetos\a#b%c.rs"));

        let unc = parse_file_uri("file://server/share/dir%201/file.rs").unwrap();
        assert_eq!(unc, PathBuf::from(r"\\server\share\dir 1\file.rs"));
    }

    #[test]
    fn ui_clicks_navigation_toggles_and_conversation_history() {
        let td = TestDir::new("ui_nav");
        let mut app = test_app(&td.path);

        let initial_theme = app.theme_mode;
        let initial_sidebar = app.sidebar_open;
        let initial_panel = app.panel_open;

        let _ = app.update(Message::ToggleTheme);
        assert_ne!(app.theme_mode, initial_theme);

        let _ = app.update(Message::ToggleSidebar);
        assert_eq!(app.sidebar_open, !initial_sidebar);

        let _ = app.update(Message::TogglePanel);
        assert_eq!(app.panel_open, !initial_panel);

        let _ = app.update(Message::ToggleOverview);
        assert!(app.overview_open);
        let _ = app.update(Message::ToggleOverview);
        assert!(!app.overview_open);

        let _ = app.update(Message::ToggleSearch);
        assert!(app.search_open);

        let _ = app.update(Message::SetPage(Page::Settings));
        assert_eq!(app.page, Page::Settings);
        let _ = app.update(Message::SetPage(Page::Conversation));
        assert_eq!(app.page, Page::Conversation);

        let _ = app.update(Message::SelectTab(PanelTab::Review));
        assert_eq!(app.panel_tab, PanelTab::Review);
        assert!(app.panel_open);

        let _ = app.update(Message::NewConversation);
        assert_eq!(app.conversations.len(), 2);
        let new_id = app.active_conversation_id;
        assert_ne!(new_id, 1);

        let _ = app.update(Message::NavBack);
        assert_eq!(app.active_conversation_id, 1);

        let _ = app.update(Message::NavForward);
        assert_eq!(app.active_conversation_id, new_id);

        let _ = app.update(Message::DeleteConversation(new_id));
        assert_eq!(app.conversations.len(), 1);
        assert_eq!(app.active_conversation_id, 1);
    }

    #[test]
    fn ui_chat_turn_streaming_permission_and_completion() {
        let td = TestDir::new("ui_chat_turn");
        let mut app = test_app(&td.path);
        app.agy_available = true;
        app.acp_connected = true;
        let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);

        let initial_mode = app.mode;
        let _ = app.update(Message::ToggleMode);
        assert_ne!(app.mode, initial_mode);

        let _ = app.update(Message::ComposerChanged("Explique o projeto".into()));
        assert_eq!(app.composer_input, "Explique o projeto");

        let _ = app.update(Message::SendPrompt);
        assert!(app.composer_input.is_empty());
        assert!(app.runtimes.get(&1).unwrap().running);

        // ACP session becomes ready and flushes queued prompt
        let _ = app.update(Message::Acp(AcpEvent::SessionReady(SessionBootstrap {
            conv_id: 1,
            session_id: "sid-ui-1".into(),
            models: Vec::new(),
            tier_name: None,
        })));
        let mut sent_prompt = false;
        while let Ok(cmd) = acp_rx.try_recv() {
            if let AcpCommand::SendPrompt {
                session_id,
                payload,
                ..
            } = cmd
            {
                if session_id == "sid-ui-1" && payload.text == "Explique o projeto" {
                    sent_prompt = true;
                }
            }
        }
        assert!(sent_prompt);

        // Agent streams thought, text, usage, and requests permission
        let _ = app.update(Message::Acp(AcpEvent::ThoughtDelta {
            session_id: "sid-ui-1".into(),
            text: "Analisando arquivos".into(),
        }));
        let _ = app.update(Message::Acp(AcpEvent::TextDelta {
            session_id: "sid-ui-1".into(),
            text: "O Tucano é um app ".into(),
        }));
        let _ = app.update(Message::Acp(AcpEvent::TextDelta {
            session_id: "sid-ui-1".into(),
            text: "em Rust.".into(),
        }));
        let _ = app.update(Message::Acp(AcpEvent::UsageUpdate {
            session_id: "sid-ui-1".into(),
            used: 1200,
            size: 32000,
            turn_tokens: Some(450),
        }));
        let _ = app.update(Message::Acp(AcpEvent::PermissionRequest {
            worker_key: MAIN_WORKER.into(),
            request: PendingPermission {
                rpc_id: 42,
                session_id: "sid-ui-1".into(),
                title: "Executar cargo test?".into(),
                is_question: true,
                warning: None,
                options: vec![PermissionOption {
                    option_id: "allow-once".into(),
                    name: "Permitir".into(),
                    kind: "allow".into(),
                    warning: None,
                }],
            },
        }));
        assert!(app.runtimes.get(&1).unwrap().pending_permission.is_some());

        // User clicks permission option
        let _ = app.update(Message::RespondPermission(42, Some("allow-once".into())));
        assert!(app.runtimes.get(&1).unwrap().pending_permission.is_none());
        let mut responded = false;
        while let Ok(cmd) = acp_rx.try_recv() {
            if let AcpCommand::ReplyPermission {
                rpc_id: 42,
                option_id: Some(opt),
                ..
            } = cmd
            {
                if opt == "allow-once" {
                    responded = true;
                }
            }
        }
        assert!(responded);

        // Turn finishes cleanly
        let _ = app.update(Message::Acp(AcpEvent::TurnFinished {
            session_id: "sid-ui-1".into(),
            stop_reason: "end_turn".into(),
            total_tokens: Some(450),
            error: None,
        }));
        let rt = app.runtimes.get(&1).unwrap();
        assert!(!rt.running);
        assert_eq!(app.active_context(), (1200, 32000));

        let agent_msg = app.conversations[0].messages.last().unwrap();
        assert_eq!(agent_msg.role, Role::Agent);
        assert!(!agent_msg.streaming);
        assert_eq!(agent_msg.text, "O Tucano é um app em Rust.");
        assert_eq!(
            agent_msg.work.as_ref().unwrap().thought,
            "Analisando arquivos"
        );
    }

    #[test]
    fn ui_diff_review_comment_flow_sends_prompt_to_agent() {
        let td = TestDir::new("ui_diff_comment");
        let mut app = test_app(&td.path);
        app.agy_available = true;
        app.acp_connected = true;
        let (acp_tx, _acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);
        app.page = Page::Settings;

        let _ = app.update(Message::OpenDiffComment {
            file: "src/main.rs".into(),
            line: Some(12),
            snippet: "+let x = 1;".into(),
        });
        let _ = app.update(Message::DiffCommentDraftChanged(
            "Renomear variável x".into(),
        ));
        let _ = app.update(Message::SaveDiffComment);
        assert_eq!(app.diff_comments.len(), 1);
        assert_eq!(app.diff_comments[0].body, "Renomear variável x");

        let _ = app.update(Message::SendDiffCommentsToAgent);
        assert!(app.diff_comments.is_empty());
        assert_eq!(app.page, Page::Conversation);
        let user_msg = app.conversations[0]
            .messages
            .iter()
            .find(|m| m.role == Role::User)
            .expect("user prompt message");
        assert!(user_msg.text.contains("src/main.rs"));
        assert!(user_msg.text.contains("Renomear variável x"));
    }

    #[test]
    fn ui_mcp_server_crud_and_session_dispatch() {
        let td = TestDir::new("ui_mcp_crud");
        let mut app = test_app(&td.path);
        let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);

        // Connected event records ACP MCP capabilities
        let _ = app.update(Message::Acp(AcpEvent::Connected {
            worker_key: MAIN_WORKER.into(),
            supports_image: true,
            supports_embedded_context: true,
            mcp_capabilities: McpCapabilities { http: true, sse: false },
        }));
        assert!(app.acp_mcp_capabilities.http);
        let _ = acp_rx.try_recv();

        // Validation error when command is empty
        let _ = app.update(Message::OpenNewMcpForm);
        let _ = app.update(Message::McpNameChanged("filesystem".into()));
        let _ = app.update(Message::SaveMcpServer);
        assert!(app.mcp_error.is_some());
        assert!(app.mcp_servers.is_empty());

        // Save valid Stdio MCP server
        let _ = app.update(Message::McpCommandChanged("npx".into()));
        let _ = app.update(Message::McpArgsChanged(
            "-y @modelcontextprotocol/server-filesystem .".into(),
        ));
        let _ = app.update(Message::McpKvChanged("NODE_ENV=production".into()));
        let _ = app.update(Message::SaveMcpServer);
        assert!(app.mcp_error.is_none());
        assert!(!app.mcp_form_open);
        assert_eq!(app.mcp_servers.len(), 1);
        let srv_id = app.mcp_servers[0].id;

        // New conversation dispatches EnsureSession with the configured MCP server
        let _ = app.update(Message::NewConversation);
        let cmd = acp_rx.try_recv().expect("EnsureSession command");
        match cmd {
            AcpCommand::EnsureSession { mcp_servers, .. } => {
                assert_eq!(mcp_servers.len(), 1);
                assert_eq!(mcp_servers[0].name, "filesystem");
                assert!(mcp_servers[0].enabled);
            }
            other => panic!("esperava EnsureSession, recebeu {:?}", other),
        }

        // Toggle and edit existing server to HTTP
        let _ = app.update(Message::ToggleMcpServer(srv_id));
        assert!(!app.mcp_servers[0].enabled);
        let _ = app.update(Message::EditMcpServer(srv_id));
        let _ = app.update(Message::McpTransportChanged(true));
        let _ = app.update(Message::McpUrlChanged("https://mcp.example.com".into()));
        let _ = app.update(Message::McpKvChanged("Authorization=Bearer tok".into()));
        let _ = app.update(Message::SaveMcpServer);
        assert_eq!(app.mcp_servers[0].transport_label(), "HTTP");
        assert!(!app.mcp_servers[0].enabled);

        // Delete server
        let _ = app.update(Message::DeleteMcpServer(srv_id));
        assert!(app.mcp_servers.is_empty());
    }

    #[test]
    fn control_bridge_handles_live_status_navigation_and_prompt() {
        let td = TestDir::new("control_bridge");
        let mut app = test_app(&td.path);
        let (acp_tx, _acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);
        app.acp_connected = true;

        // 1. status
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let req = crate::control::ControlRequest {
            method: "status".into(),
            params: serde_json::json!({}),
            reply_tx: tx,
        };
        let _ = app.update(Message::Control(crate::control::ControlEvent::Request(
            std::sync::Arc::new(std::sync::Mutex::new(Some(req))),
        )));
        let status = rx.try_recv().expect("status reply").expect("status ok");
        assert_eq!(status["acp_connected"], serde_json::Value::Bool(true));

        // 2. navigate to settings + editor tab
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let req = crate::control::ControlRequest {
            method: "navigate".into(),
            params: serde_json::json!({ "page": "settings", "panel_tab": "editor" }),
            reply_tx: tx,
        };
        let _ = app.update(Message::Control(crate::control::ControlEvent::Request(
            std::sync::Arc::new(std::sync::Mutex::new(Some(req))),
        )));
        let nav = rx.try_recv().expect("nav reply").expect("nav ok");
        assert_eq!(nav["page"], "Settings");
        assert_eq!(nav["panel_tab"], "Editor");

        // 3. send_prompt switches back to Conversation and appends user message
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let req = crate::control::ControlRequest {
            method: "send_prompt".into(),
            params: serde_json::json!({ "prompt": "Olá Tucano via MCP" }),
            reply_tx: tx,
        };
        let _ = app.update(Message::Control(crate::control::ControlEvent::Request(
            std::sync::Arc::new(std::sync::Mutex::new(Some(req))),
        )));
        let sent = rx.try_recv().expect("send reply").expect("send ok");
        assert_eq!(sent["sent"], serde_json::Value::Bool(true));
        assert_eq!(app.page, Page::Conversation);
        assert!(app
            .active_conversation()
            .unwrap()
            .messages
            .iter()
            .any(|m| m.text == "Olá Tucano via MCP"));
    }

    #[test]
    fn terminal_multi_tab_lifecycle() {
        let td = TestDir::new("term_tabs");
        let mut app = test_app(&td.path);
        let (pty_tx, mut pty_rx) = mpsc::unbounded_channel();
        app.pty_tx = Some(pty_tx);

        let _ = app.update(Message::NewTerminalTab);
        assert_eq!(app.terminal_tabs_for_active_cwd().len(), 2);
        let tab1_id = app.terminal_tabs[0].id;
        let tab2_id = app.terminal_tabs[1].id;
        assert_ne!(app.terminal_tabs[0].pty_key, app.terminal_tabs[1].pty_key);

        let _ = app.update(Message::SelectTerminalTab(tab1_id));
        assert_eq!(app.active_pty_key(), app.terminal_tabs[0].pty_key);

        let _ = app.update(Message::CloseTerminalTab(tab2_id));
        assert_eq!(app.terminal_tabs_for_active_cwd().len(), 1);
        let mut saw_close = false;
        while let Ok(cmd) = pty_rx.try_recv() {
            if matches!(cmd, PtyCommand::Close { .. }) {
                saw_close = true;
            }
        }
        assert!(saw_close);
    }

    #[test]
    fn browser_preview_attaches_png_to_chat() {
        let td = TestDir::new("browser_preview");
        let mut app = test_app(&td.path);
        let fake_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let _ = app.update(Message::BrowserPreviewLoaded(Ok(
            crate::browser::BrowserCapture {
                url: "http://localhost:3000".into(),
                png_bytes: fake_png.clone(),
            },
        )));
        assert_eq!(app.browser_history.first().map(String::as_str), Some("http://localhost:3000"));
        let _ = app.update(Message::AttachBrowserPreviewToChat);
        assert_eq!(app.composer_images.len(), 1);
        assert_eq!(app.composer_images[0].bytes, fake_png);
    }

    #[test]
    fn customization_creates_skill_and_applies_in_chat() {
        let td = TestDir::new("custom_skill");
        let mut app = test_app(&td.path);
        if let Some(p) = app.projects.first_mut() {
            p.path = td.path.clone();
        }
        app.current_dir = td.path.clone();
        let _ = app.update(Message::ToggleSkillForm);
        let _ = app.update(Message::SkillNameChanged("Minha Skill".into()));
        let _ = app.update(Message::SkillDescChanged("Descrição teste".into()));
        let _ = app.update(Message::CreateSkillFile);

        let skill_path = td.path.join(".agents").join("skills").join("minha-skill").join("SKILL.md");
        assert!(skill_path.is_file());
        assert!(app.editor_tabs.iter().any(|t| t.path == skill_path));

        let _ = app.update(Message::UseCustomizationInChat(".agents/skills/minha-skill/SKILL.md".into()));
        assert_eq!(app.page, Page::Conversation);
        assert!(app.composer_input.contains("minha-skill/SKILL.md"));

        let _ = app.update(Message::SetCustomizationFilter(CustomizationFilter::Global));
        assert_eq!(app.customization_filter, CustomizationFilter::Global);
        let _ = app.update(Message::CustomizationSearchChanged("rust".into()));
        assert_eq!(app.customization_search, "rust");

        // Abrir no Editor a partir de Customizações deve voltar para Page::Conversation e exibir a aba Editor
        app.page = Page::Customizations;
        app.panel_open = false;
        let _ = app.update(Message::OpenFile(skill_path.clone()));
        assert_eq!(app.page, Page::Conversation);
        assert!(app.panel_open);
        assert_eq!(app.panel_tab, PanelTab::Editor);
    }

    #[test]
    fn artifact_pane_hidden_on_system_pages_and_restored_on_conversation() {
        let td = TestDir::new("panel_system_pages");
        let mut app = test_app(&td.path);

        assert_eq!(app.page, Page::Conversation);
        assert!(app.panel_open);
        assert!(app.shows_artifact_pane());

        for sys_page in [Page::Settings, Page::Automations, Page::Customizations] {
            let _ = app.update(Message::SetPage(sys_page));
            assert_eq!(app.page, sys_page);
            assert!(app.panel_open, "panel_open preference should be preserved");
            assert!(
                !app.shows_artifact_pane(),
                "artifact pane must stay hidden on {:?}",
                sys_page
            );
        }

        let _ = app.update(Message::SetPage(Page::Conversation));
        assert!(app.shows_artifact_pane());

        let _ = app.update(Message::TogglePanel);
        assert!(!app.shows_artifact_pane());

        // Opening a file from a system page switches back to Conversation and shows the editor pane
        let file = td.path.join("sample.rs");
        std::fs::write(&file, "fn ok() {}\n").unwrap();
        let _ = app.update(Message::SetPage(Page::Customizations));
        assert!(!app.shows_artifact_pane());
        let _ = app.update(Message::OpenFile(file));
        assert_eq!(app.page, Page::Conversation);
        assert!(app.shows_artifact_pane());
        assert_eq!(app.panel_tab, PanelTab::Editor);
    }

    #[test]
    fn panel_splitter_drag_resizes_clamps_and_persists() {
        let td = TestDir::new("panel_splitter_drag");
        let state_path = td.path.join("state.json");
        let (mut app, _) = TucanoApp::from_state_path(state_path.clone());
        assert_eq!(app.panel_width, DEFAULT_PANEL_WIDTH);

        // Hover and drag left by 120px -> grows from 520 to 640
        let _ = app.update(Message::PanelSplitterHover(true));
        let _ = app.update(Message::PanelResizeMove(900.0));
        let _ = app.update(Message::PanelResizeStart);
        assert!(app.panel_dragging);

        let _ = app.update(Message::PanelResizeMove(780.0));
        assert_eq!(app.panel_width, 640.0);

        // Drag far left -> clamps to MAX_PANEL_WIDTH (920.0)
        let _ = app.update(Message::PanelResizeMove(100.0));
        assert_eq!(app.panel_width, crate::storage::MAX_PANEL_WIDTH);

        // Drag far right -> clamps to MIN_PANEL_WIDTH (360.0)
        let _ = app.update(Message::PanelResizeMove(1500.0));
        assert_eq!(app.panel_width, crate::storage::MIN_PANEL_WIDTH);

        // Settle at 680.0 and release -> persists to state.json
        let _ = app.update(Message::PanelResizeMove(740.0));
        assert_eq!(app.panel_width, 680.0);
        let _ = app.update(Message::PanelResizeEnd);
        assert!(!app.panel_dragging);

        let (reloaded, _) = TucanoApp::from_state_path(state_path);
        assert_eq!(reloaded.panel_width, 680.0);
    }

    #[test]
    fn sidebar_relative_time_formatting_and_updated_at_lifecycle() {
        use crate::model::format_relative_time;

        let base = 1_770_000_000i64;
        assert_eq!(format_relative_time(base, base), "agora");
        assert_eq!(format_relative_time(base + 30, base), "agora");
        assert_eq!(format_relative_time(base - 300, base), "5m");
        assert_eq!(format_relative_time(base - 7_200, base), "2h");
        assert_eq!(format_relative_time(base - 3 * 86_400, base), "3d");
        assert_eq!(format_relative_time(base - 400 * 86_400, base), "1a");

        let td = TestDir::new("sidebar_rel_time");
        let mut app = test_app(&td.path);
        app.agy_available = true;
        app.acp_connected = true;
        let (acp_tx, _acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);

        // New conversation gets updated_at populated
        let _ = app.update(Message::NewConversation);
        let new_id = app.active_conversation_id;
        assert!(app.active_conversation().unwrap().updated_at.is_some());

        // Sending a new message bumps updated_at
        let old_ts = 1_700_000_000i64;
        app.conversations
            .iter_mut()
            .find(|c| c.id == new_id)
            .unwrap()
            .updated_at = Some(old_ts);
        app.composer_input = "Atualizar timestamp".into();
        let _ = app.update(Message::SendPrompt);
        let bumped = app
            .conversations
            .iter()
            .find(|c| c.id == new_id)
            .unwrap()
            .updated_at
            .expect("updated_at set");
        assert!(bumped > old_ts);

        // Legacy conversation with updated_at == None falls back to message/created timestamp
        let conv = app.conversations.iter_mut().find(|c| c.id == new_id).unwrap();
        conv.updated_at = None;
        let expected = conv.messages.last().unwrap().created.timestamp();
        assert_eq!(conv.effective_updated_at(), expected);
    }

    #[test]
    fn sidebar_pin_and_reorder_persists_to_storage() {
        let td = TestDir::new("sidebar_pin");
        let mut app = test_app(&td.path);

        let _ = app.update(Message::NewConversation);
        let c2 = app.active_conversation_id;
        let _ = app.update(Message::NewConversation);
        let c3 = app.active_conversation_id;

        // Default order is newest first: [c3, c2, 1]
        let ids_before: Vec<usize> = app
            .filtered_conversations_for_project(1)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids_before, vec![c3, c2, 1]);

        // Pin oldest conversation (id=1) -> moves to the top
        let _ = app.update(Message::TogglePinConversation(1));
        assert!(app.conversations.iter().find(|c| c.id == 1).unwrap().pinned);
        let ids_pinned_1: Vec<usize> = app
            .filtered_conversations_for_project(1)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids_pinned_1, vec![1, c3, c2]);

        // Pin c2 as well -> both pinned ahead of unpinned c3
        let _ = app.update(Message::TogglePinConversation(c2));
        let ids_pinned_both: Vec<usize> = app
            .filtered_conversations_for_project(1)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids_pinned_both, vec![c2, 1, c3]);

        // Unpin id=1 -> c2 stays first
        let _ = app.update(Message::TogglePinConversation(1));
        let ids_after_unpin: Vec<usize> = app
            .filtered_conversations_for_project(1)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids_after_unpin, vec![c2, c3, 1]);

        // Verify persistence roundtrip
        let (reloaded, _) = TucanoApp::from_state_path(app.state_path.clone());
        assert!(reloaded.conversations.iter().find(|c| c.id == c2).unwrap().pinned);
        assert!(!reloaded.conversations.iter().find(|c| c.id == 1).unwrap().pinned);
        assert!(reloaded
            .conversations
            .iter()
            .find(|c| c.id == c2)
            .unwrap()
            .updated_at
            .is_some());
    }

    #[test]
    fn sidebar_rename_conversation_commit_escape_and_empty_guard() {
        let td = TestDir::new("sidebar_rename");
        let mut app = test_app(&td.path);

        // Start rename and cancel via Esc (PopupEscape)
        let _ = app.update(Message::StartRenameConversation(1));
        assert_eq!(app.renaming_conversation_id, Some(1));
        assert_eq!(app.rename_conversation_input, "Conversa 1");
        let _ = app.update(Message::RenameConversationInputChanged("Descartado".into()));
        let _ = app.update(Message::PopupEscape);
        assert_eq!(app.renaming_conversation_id, None);
        assert!(app.rename_conversation_input.is_empty());
        assert_eq!(app.conversations[0].title, "Conversa 1");

        // Blank/whitespace title must not overwrite existing title
        let _ = app.update(Message::StartRenameConversation(1));
        let _ = app.update(Message::RenameConversationInputChanged("   ".into()));
        let _ = app.update(Message::CommitRenameConversation);
        assert_eq!(app.renaming_conversation_id, None);
        assert_eq!(app.conversations[0].title, "Conversa 1");

        // Valid rename trims, updates title and persists
        let _ = app.update(Message::StartRenameConversation(1));
        let _ = app.update(Message::RenameConversationInputChanged(
            "  Refatoração da Sidebar  ".into(),
        ));
        let _ = app.update(Message::CommitRenameConversation);
        assert_eq!(app.renaming_conversation_id, None);
        assert_eq!(app.conversations[0].title, "Refatoração da Sidebar");

        let reloaded = load_state_from(&app.state_path).expect("state saved");
        assert_eq!(reloaded.conversations[0].title, "Refatoração da Sidebar");
    }

    #[test]
    fn sidebar_delete_conversation_two_click_and_safe_fallback() {
        let td = TestDir::new("sidebar_delete");
        let mut app = test_app(&td.path);

        let p2_dir = td.path.join("proj2");
        std::fs::create_dir_all(&p2_dir).unwrap();
        app.projects.push(Project {
            id: 2,
            name: "Proj2".into(),
            path: p2_dir,
            expanded: true,
        });
        let p2_conv_id = app.create_new_conversation(2);
        let p1_conv2_id = app.create_new_conversation(1);
        app.active_project_id = 1;
        app.active_conversation_id = p1_conv2_id;

        // First click arms confirmation; Cancel / Esc disarms without deleting
        let _ = app.update(Message::RequestDeleteConversation(p1_conv2_id));
        assert_eq!(app.confirm_delete_conversation, Some(p1_conv2_id));
        assert_eq!(app.conversations.len(), 3);
        let _ = app.update(Message::CancelDeleteConversation);
        assert_eq!(app.confirm_delete_conversation, None);
        assert_eq!(app.conversations.len(), 3);

        // Re-arm and confirm delete -> falls back to remaining conversation in SAME project (id=1)
        let _ = app.update(Message::RequestDeleteConversation(p1_conv2_id));
        let _ = app.update(Message::DeleteConversation(p1_conv2_id));
        assert_eq!(app.confirm_delete_conversation, None);
        assert_eq!(app.conversations.len(), 2);
        assert_eq!(app.active_conversation_id, 1);
        assert_eq!(app.active_project_id, 1);

        // Delete last conversation in project 1 -> safely falls back to project 2's conversation
        let _ = app.update(Message::DeleteConversation(1));
        assert_eq!(app.conversations.len(), 1);
        assert_eq!(app.active_conversation_id, p2_conv_id);
        assert_eq!(app.active_project_id, 2);

        // Delete the ONLY remaining conversation in app -> resets safely, never leaves 0 conversations
        app.conversations[0].title = "Última conversa".into();
        app.conversations[0].pinned = true;
        let _ = app.update(Message::DeleteConversation(p2_conv_id));
        assert_eq!(app.conversations.len(), 1);
        assert!(app.active_conversation().is_some());
        assert_eq!(app.active_conversation().unwrap().title, "Nova conversa");
        assert!(!app.active_conversation().unwrap().pinned);
        assert!(app.active_conversation().unwrap().messages.is_empty());
    }

    #[test]
    fn sidebar_filter_and_running_indicator() {
        let td = TestDir::new("sidebar_filter_run");
        let mut app = test_app(&td.path);
        app.conversations[0].title = "Refatorar Auth".into();

        let _ = app.update(Message::NewConversation);
        let c2 = app.active_conversation_id;
        app.conversations.iter_mut().find(|c| c.id == c2).unwrap().title =
            "Corrigir Sidebar".into();

        let _ = app.update(Message::NewConversation);
        let c3 = app.active_conversation_id;
        app.conversations.iter_mut().find(|c| c.id == c3).unwrap().title = "Auth OAuth".into();

        // Pin id=1 ("Refatorar Auth")
        let _ = app.update(Message::TogglePinConversation(1));

        // Filter case-insensitive "auth" -> keeps pinned "Refatorar Auth" first, then "Auth OAuth"
        let _ = app.update(Message::SearchChanged("  aUtH ".into()));
        let filtered_ids: Vec<usize> = app
            .filtered_conversations_for_project(1)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(filtered_ids, vec![1, c3]);

        // Unmatched query yields empty list
        let _ = app.update(Message::SearchChanged("sem-correspondencia".into()));
        assert!(app.filtered_conversations_for_project(1).is_empty());

        // ClearSearch restores full list with pinned first
        let _ = app.update(Message::ClearSearch);
        assert!(app.search_query.is_empty());
        let restored_ids: Vec<usize> = app
            .filtered_conversations_for_project(1)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(restored_ids, vec![1, c3, c2]);

        // Running indicator and pulse tick
        assert!(!app.is_conv_running(c3));
        assert!(!app.has_any_running_conv());
        app.runtimes.entry(c3).or_default().running = true;
        assert!(app.is_conv_running(c3));
        assert!(app.has_any_running_conv());
        assert!(!app.is_conv_running(c2));

        let phase0 = app.activity_pulse_phase;
        let _ = app.update(Message::ActivityPulseTick);
        assert_ne!(app.activity_pulse_phase, phase0);

        app.runtimes.get_mut(&c3).unwrap().running = false;
        assert!(!app.is_conv_running(c3));
    }

    #[test]
    fn sidebar_hydrates_legacy_state_without_pinned_or_updated_at() {
        let td = TestDir::new("sidebar_legacy_hydrate");
        let path = td.path.join("legacy_state.json");
        std::fs::write(
            &path,
            r#"{
                "version": 1,
                "theme_mode": "dark",
                "mode": "auto",
                "selected_family_name": null,
                "selected_effort": null,
                "projects": [{"id": 1, "name": "Tucano", "path": "C:\\Tucano", "expanded": true}],
                "active_project_id": 1,
                "conversations": [{
                    "id": 42,
                    "project_id": 1,
                    "agy_conversation_id": null,
                    "title": "Conversa Legada",
                    "created": "2026-12-26T12:00:00Z",
                    "messages": []
                }],
                "active_conversation_id": 42
            }"#,
        )
        .unwrap();

        let (app, _) = TucanoApp::from_state_path(path);
        assert_eq!(app.conversations.len(), 1);
        let conv = &app.conversations[0];
        assert_eq!(conv.id, 42);
        assert!(!conv.pinned);
        assert_eq!(conv.updated_at, None);
        assert!(conv.effective_updated_at() > 0);
    }

    #[test]
    fn queued_prompt_during_active_turn_auto_dispatches_on_success() {
        let td = TestDir::new("queue_auto_dispatch");
        let mut app = test_app(&td.path);
        app.agy_available = true;
        app.acp_connected = true;
        let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);
        app.conversations[0].agy_conversation_id = Some("sid-q1".into());
        app.loaded_sessions
            .insert((MAIN_WORKER.into(), "sid-q1".into()));

        // Start turn 1
        let _ = app.update(Message::ComposerChanged("Primeiro prompt".into()));
        let _ = app.update(Message::SendPrompt);
        assert!(app.is_active_running());
        assert!(app.active_runtime().unwrap().queued_prompts.is_empty());

        let mut sent_first = false;
        while let Ok(cmd) = acp_rx.try_recv() {
            if let AcpCommand::SendPrompt { payload, .. } = cmd {
                if payload.text == "Primeiro prompt" {
                    sent_first = true;
                }
            }
        }
        assert!(sent_first);

        // User sends two prompts while turn 1 is still running -> queued in FIFO order
        let _ = app.update(Message::ComposerChanged("Segundo prompt".into()));
        let _ = app.update(Message::SendPrompt);
        let _ = app.update(Message::ComposerChanged("Terceiro prompt".into()));
        let _ = app.update(Message::SendPrompt);

        assert!(app.composer_input.is_empty());
        assert_eq!(app.active_runtime().unwrap().queued_prompts.len(), 2);
        assert_eq!(
            app.active_runtime().unwrap().queued_prompts.front().map(String::as_str),
            Some("Segundo prompt")
        );
        // Nothing sent over ACP yet for queued prompts
        assert!(acp_rx.try_recv().is_err());

        // Turn 1 finishes cleanly -> automatically dispatches "Segundo prompt"
        let _ = app.update(Message::Acp(AcpEvent::TurnFinished {
            session_id: "sid-q1".into(),
            stop_reason: "end_turn".into(),
            total_tokens: Some(120),
            error: None,
        }));

        assert!(app.is_active_running());
        assert_eq!(app.active_runtime().unwrap().queued_prompts.len(), 1);
        assert_eq!(
            app.active_runtime().unwrap().queued_prompts.front().map(String::as_str),
            Some("Terceiro prompt")
        );

        let mut sent_second = false;
        while let Ok(cmd) = acp_rx.try_recv() {
            if let AcpCommand::SendPrompt {
                session_id,
                payload,
                ..
            } = cmd
            {
                if session_id == "sid-q1" && payload.text == "Segundo prompt" {
                    sent_second = true;
                }
            }
        }
        assert!(sent_second);
        assert!(app.conversations[0]
            .messages
            .iter()
            .any(|m| m.role == Role::User && m.text == "Segundo prompt"));

        // Remove & Clear queue management works
        let _ = app.update(Message::RemoveQueuedPrompt(0));
        assert!(app.active_runtime().unwrap().queued_prompts.is_empty());
    }

    #[test]
    fn cancel_turn_stop_turn_does_not_dispatch_queued_prompts() {
        let td = TestDir::new("queue_cancel_turn");
        let mut app = test_app(&td.path);
        app.agy_available = true;
        app.acp_connected = true;
        let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);
        app.conversations[0].agy_conversation_id = Some("sid-q2".into());
        app.loaded_sessions
            .insert((MAIN_WORKER.into(), "sid-q2".into()));

        // Start turn 1 and enqueue a follow-up prompt
        let _ = app.update(Message::ComposerChanged("Prompt em curso".into()));
        let _ = app.update(Message::SendPrompt);
        while acp_rx.try_recv().is_ok() {}

        let _ = app.update(Message::ComposerChanged("Prompt na fila".into()));
        let _ = app.update(Message::SendPrompt);
        assert_eq!(app.active_runtime().unwrap().queued_prompts.len(), 1);

        // User clicks Parar (CancelTurn / stop_turn)
        let _ = app.update(Message::CancelTurn);
        let mut saw_cancel = false;
        while let Ok(cmd) = acp_rx.try_recv() {
            if matches!(cmd, AcpCommand::Cancel { .. }) {
                saw_cancel = true;
            }
        }
        assert!(saw_cancel);

        // Even if TurnFinished arrives (cancelled or racing end_turn), queue must NOT auto-dispatch
        let _ = app.update(Message::Acp(AcpEvent::TurnFinished {
            session_id: "sid-q2".into(),
            stop_reason: "cancelled".into(),
            total_tokens: None,
            error: None,
        }));

        assert!(!app.is_active_running());
        assert_eq!(app.active_runtime().unwrap().queued_prompts.len(), 1);
        assert_eq!(
            app.active_runtime().unwrap().queued_prompts.front().map(String::as_str),
            Some("Prompt na fila")
        );
        assert!(acp_rx.try_recv().is_err());
        assert!(!app.conversations[0]
            .messages
            .iter()
            .any(|m| m.role == Role::User && m.text == "Prompt na fila"));

        // ClearQueuedPrompts empties the queue cleanly
        let _ = app.update(Message::ClearQueuedPrompts);
        assert!(app.active_runtime().unwrap().queued_prompts.is_empty());
    }

    #[test]
    fn resend_prompt_for_message_resends_matching_preceding_user_prompt() {
        let td = TestDir::new("resend_prompt");
        let mut app = test_app(&td.path);
        app.agy_available = true;
        app.acp_connected = true;
        let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
        app.acp_tx = Some(acp_tx);
        app.conversations[0].agy_conversation_id = Some("sid-resend".into());
        app.loaded_sessions
            .insert((MAIN_WORKER.into(), "sid-resend".into()));

        let now = Local::now();
        app.conversations[0].messages = vec![
            ChatMessage {
                id: 101,
                role: Role::User,
                mode: Mode::Auto,
                text: "Primeiro pedido".into(),
                attachments: Vec::new(),
                work: None,
                artifact_id: None,
                created: now,
                streaming: false,
            },
            ChatMessage {
                id: 102,
                role: Role::Agent,
                mode: Mode::Auto,
                text: "Primeira resposta".into(),
                attachments: Vec::new(),
                work: None,
                artifact_id: None,
                created: now,
                streaming: false,
            },
            ChatMessage {
                id: 103,
                role: Role::User,
                mode: Mode::Auto,
                text: "Segundo pedido".into(),
                attachments: Vec::new(),
                work: None,
                artifact_id: None,
                created: now,
                streaming: false,
            },
            ChatMessage {
                id: 104,
                role: Role::Agent,
                mode: Mode::Auto,
                text: "Segunda resposta".into(),
                attachments: Vec::new(),
                work: None,
                artifact_id: None,
                created: now,
                streaming: false,
            },
        ];

        // Preserve any unfinished composer draft while resending an earlier prompt
        app.composer_input = "rascunho em edição".into();
        let _ = app.update(Message::ResendPromptForMessage(102));

        assert!(app.is_active_running());
        assert_eq!(app.composer_input, "rascunho em edição");
        let mut resent_text = None;
        while let Ok(cmd) = acp_rx.try_recv() {
            if let AcpCommand::SendPrompt { payload, .. } = cmd {
                resent_text = Some(payload.text);
            }
        }
        assert_eq!(resent_text.as_deref(), Some("Primeiro pedido"));

        // While a turn is running, ResendPromptForMessage is ignored
        let msg_count = app.conversations[0].messages.len();
        let _ = app.update(Message::ResendPromptForMessage(104));
        assert_eq!(app.conversations[0].messages.len(), msg_count);
        assert!(acp_rx.try_recv().is_err());
    }

    #[test]
    fn parse_slash_segments_detects_commands_and_ignores_paths_and_urls() {
        assert_eq!(
            parse_slash_segments("/plan organizar backlog"),
            vec![
                PromptSegment::Command("/plan"),
                PromptSegment::Text(" organizar backlog"),
            ]
        );
        assert_eq!(
            parse_slash_segments("Rode /review e depois /fix-errors."),
            vec![
                PromptSegment::Text("Rode "),
                PromptSegment::Command("/review"),
                PromptSegment::Text(" e depois "),
                PromptSegment::Command("/fix-errors"),
                PromptSegment::Text("."),
            ]
        );
        assert_eq!(
            parse_slash_segments("/diff"),
            vec![PromptSegment::Command("/diff")]
        );
        // Must NOT match URLs, relative file paths, Unix paths, numeric slashes, or comments
        let plain = "Veja https://example.com/plan, src/ui/chat.rs, /usr/local/bin, /123 e //nota";
        assert_eq!(
            parse_slash_segments(plain),
            vec![PromptSegment::Text(plain)]
        );
        assert_eq!(
            preview_queued_prompt("  linha 1\n   linha 2  "),
            "linha 1 linha 2"
        );
    }
}

