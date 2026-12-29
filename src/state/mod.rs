mod acp_handlers;
mod chat;
mod control;
mod editor;
mod fleet;
mod helpers;

pub use fleet::{classify_fleet_bucket, FleetBucket, FleetCard};
#[cfg(test)]
mod tests;

pub use helpers::{filter_customizations, scan_page_assets};
#[cfg(test)]
use helpers::scan_customizations;
use helpers::{
    build_directory_context_summary, create_github_pr, extract_lines_around, fetch_models_task,
    fetch_usage_task, handle_panel_drag_event, handle_shortcut, handle_shortcut_base,
    load_git_commit_diff, load_git_history, load_git_review_task, load_or_backup_state,
    move_cursor_to_line, open_in_browser, parse_file_uri, parse_rfc3339_local, read_file_bounded,
    run_git_action_task, run_git_diff_bounded, scan_page_assets_with_home,
};

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine as _;
use chrono::{DateTime, Local};
use iced::keyboard;
use iced::widget::image::Handle;
use iced::widget::{text_editor, text_input};
use iced::{Subscription, Task};
use tokio::sync::mpsc;

use crate::acp::{
    parse_fallback_questions_from_text, pick_auto_allow_option, worktree_worker_key, AcpCommand,
    AcpEvent, PendingQuestions, PromptImage, PromptPayload, PromptResource, MAIN_WORKER,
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
use crate::plugins::{
    create_plugin_scaffold, scan_plugins, tucano_plugins_dir, PluginCategory, PluginEntry,
    PluginInstallFilter, PluginSort,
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
#[cfg(test)]
use crate::storage::load_state_from;
use crate::storage::{
    clamp_panel_width, default_state_path, delete_conversation_jsonl, load_state_with_jsonl,
    save_state_incremental, PersistedConversation, PersistedMessage, PersistedProject,
    PersistedState, DEFAULT_PANEL_WIDTH,
};
use crate::theme::ThemeMode;
use crate::worktree::{
    create_worktree, list_external_worktrees, merge_worktree, remove_worktree, ExternalWorktree,
    WorktreeInfo,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TriageKind {
    Permission = 0,
    Question = 1,
    Running = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriageItem {
    pub conv_id: usize,
    pub project_name: String,
    pub title: String,
    pub branch: Option<String>,
    pub kind: TriageKind,
    pub checkpoint: Option<String>,
}

pub const LOGO_BYTES: &[u8] = include_bytes!("../../tucano-logo-laranja-quadrado.png");

pub(super) fn normalize_path_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/");
    #[cfg(target_os = "windows")]
    {
        if let Some(rest) = s.strip_prefix("//?/") {
            if !rest.starts_with("UNC/") {
                s = rest.to_string();
            }
        }
        s = s.to_ascii_lowercase();
    }
    while s.len() > 1 && s.ends_with('/') {
        if s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }
    s
}

pub(super) fn path_is_within(path: &Path, root: &Path) -> bool {
    let p = normalize_path_key(path);
    let r = normalize_path_key(root);
    if r.is_empty() {
        return false;
    }
    if p == r {
        return true;
    }
    if r.ends_with('/') {
        p.starts_with(&r)
    } else {
        p.starts_with(&r) && p.as_bytes().get(r.len()) == Some(&b'/')
    }
}

async fn remove_worktree_with_retry(
    repo_path: PathBuf,
    wt_path: PathBuf,
    branch: Option<String>,
    delete_branch: bool,
) -> Result<(), String> {
    tokio::time::sleep(Duration::from_millis(250)).await;
    let res =
        remove_worktree(repo_path.clone(), wt_path.clone(), branch.clone(), delete_branch).await;
    if res.is_ok() {
        return Ok(());
    }
    tokio::time::sleep(Duration::from_millis(400)).await;
    remove_worktree(repo_path, wt_path, branch, delete_branch).await
}

pub fn sidebar_search_input_id() -> text_input::Id {
    text_input::Id::new("sidebar-search-input")
}

pub fn sidebar_rename_input_id() -> text_input::Id {
    text_input::Id::new("sidebar-rename-input")
}

pub fn composer_input_id() -> text_input::Id {
    text_input::Id::new("composer-input")
}

pub fn quick_open_input_id() -> text_input::Id {
    text_input::Id::new("quick-open-input")
}

pub fn editor_find_input_id() -> text_input::Id {
    text_input::Id::new("editor-find-input")
}

pub fn lsp_rename_input_id() -> text_input::Id {
    text_input::Id::new("lsp-rename-input")
}

#[cfg(not(test))]
enum PersistJob {
    Save {
        path: PathBuf,
        state: Box<PersistedState>,
        dirty: Vec<usize>,
    },
    Delete {
        path: PathBuf,
        conv_id: usize,
    },
}

#[cfg(not(test))]
fn enqueue_persist_job(job: PersistJob) -> Result<(), PersistJob> {
    static TX: std::sync::OnceLock<Option<std::sync::mpsc::Sender<PersistJob>>> =
        std::sync::OnceLock::new();
    let opt_tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<PersistJob>();
        std::thread::Builder::new()
            .name("tucano-persist".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    match job {
                        PersistJob::Save { path, state, dirty } => {
                            if let Err(e) = save_state_incremental(&path, &state, &dirty) {
                                eprintln!("Tucano: falha ao salvar estado: {}", e);
                            }
                        }
                        PersistJob::Delete { path, conv_id } => {
                            delete_conversation_jsonl(&path, conv_id);
                        }
                    }
                }
            })
            .ok()
            .map(|_| tx)
    });
    let Some(tx) = opt_tx else {
        return Err(job);
    };
    tx.send(job).map_err(|e| e.0)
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
#[allow(clippy::enum_variant_names)]
pub enum Message {
    ToggleTheme,
    ToggleSidebar,
    TogglePanel,
    PanelSplitterHover(bool),
    PanelResizeStart,
    PanelResizeMove(f32),
    PanelResizeEnd,
    WindowResized(f32, f32),
    ToggleOverview,
    ToggleFleet,
    OpenFleetCard(usize),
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
    ExternalWorktreesLoaded(usize, Vec<ExternalWorktree>),
    ImportExternalWorktree(usize, ExternalWorktree),
    JumpToNextAttention,
    MergeActiveWorktree,
    WorktreeMerged(usize, Result<String, String>),
    RemoveActiveWorktree,
    WorktreeRemoved(usize, Result<(), String>),

    // Track A — Rich Composer
    ComposerChanged(String),
    ToggleContextMenu,
    AttachFileToComposer,
    AttachFolderToComposer,
    TriggerComposerMentions,
    TriggerComposerActions,
    ContextActionBrowser,
    PasteImageFromClipboard,
    RemoveComposerImage(usize),
    RemoveComposerMention(usize),
    SelectMentionItem(usize),
    MentionSearchLoaded(u64, String, Vec<FileMatch>),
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
    // Interactive Question Bar (ask_question)
    QuestionSelectOption(usize, usize),
    QuestionToggleOther(usize),
    QuestionOtherChanged(usize, String),
    QuestionNavigate(usize),
    QuestionPrev,
    QuestionNext,
    QuestionToggleCollapse,
    SubmitQuestions,
    DismissQuestions,
    ModelsLoaded(Result<Vec<AgyModelFamily>, String>),
    UsageLoaded(Result<Vec<AgyQuota>, String>),
    RefreshAgy,
    ToggleModelPicker,
    ModelSearchChanged(String),
    SelectModelFamily(usize),
    SelectEffort(String),
    CycleEffort,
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
    DraftCommitWithAgent,
    GitCreatePr,
    GitCheckCi,
    GitCiChecked(usize, Result<Vec<String>, String>),
    GitPrCreated(usize, Result<String, String>),
    GitActionFinished(usize, Result<String, String>),

    // Track C — ConPTY Terminal
    Pty(PtyEvent),
    TermInputChanged(String),
    ToggleEditorFind,
    EditorFindQueryChanged(String),
    EditorFindNext,
    EditorFindPrev,
    CloseEditorFind,
    RunTermCommand,
    TerminalHistoryPrev,
    TerminalHistoryNext,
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
    #[cfg_attr(not(test), allow(dead_code))]
    McpKvChanged(String),
    McpKvAction(text_editor::Action),
    SaveMcpServer,
    ToggleMcpServer(usize),
    DeleteMcpServer(usize),

    BrowserUrlChanged(String),
    SetBrowserViewport(crate::browser::BrowserViewport),
    OpenExternalUrl,
    CaptureBrowserPreview,
    BrowserPreviewLoaded(Result<crate::browser::BrowserCapture, String>),
    AttachBrowserPreviewToChat,
    SelectBrowserHistory(String),
    ToggleBrowserInspectMode,
    InspectBrowserPoint(f32, f32),
    BrowserElementInspected(
        Result<(crate::browser::BrowserCapture, crate::browser::PickedElement), String>,
    ),
    AttachPickedElementToChat,
    ClearPickedElement,
    // Customizations / Skills manager
    ToggleSkillForm,
    SkillNameChanged(String),
    SkillDescChanged(String),
    CreateSkillFile,
    CreateAgentsMdFile,
    UseCustomizationInChat(String),
    SetCustomizationFilter(CustomizationFilter),
    CustomizationSearchChanged(String),
    // Plugins marketplace manager
    RefreshPlugins,
    PluginSearchChanged(String),
    SetPluginInstallFilter(PluginInstallFilter),
    SetPluginCategory(PluginCategory),
    CyclePluginSort,
    TogglePluginForm,
    PluginNameChanged(String),
    PluginDescChanged(String),
    PluginNewCategoryChanged(PluginCategory),
    CreatePluginScaffold,
    TogglePluginEnabled(String),
    OpenPluginFile(PathBuf),
    ClearPluginNotice,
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
    pub fleet_open: bool,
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
    pub context_menu_open: bool,
    pub mention_menu_open: bool,
    pub mention_results: Vec<MentionItem>,
    pub mention_selected: usize,
    mention_search_gen: u64,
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
    cancel_deadlines: HashMap<usize, Instant>,
    pub worktree_notice: Option<String>,
    pub external_worktrees: HashMap<usize, Vec<ExternalWorktree>>,

    pub current_dir: PathBuf,
    pub expanded_dirs: HashSet<PathBuf>,
    pub tree_rows: Vec<TreeRow>,
    pub editor_tabs: Vec<EditorTab>,
    pub active_editor_tab: Option<usize>,
    pub confirm_close_tab: Option<usize>,
    pub editor_notice: Option<String>,
    pub editor_problems_open: bool,
    pub editor_find_open: bool,
    pub editor_find_query: String,
    pub editor_find_index: usize,
    editor_find_cache: Vec<usize>,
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
    pub cached_plugins: Vec<PluginEntry>,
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
    pub terminal_history: Vec<String>,
    pub terminal_history_idx: Option<usize>,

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
    pub mcp_kv_content: text_editor::Content,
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
    pub browser_viewport: crate::browser::BrowserViewport,
    pub browser_preview_viewport: crate::browser::BrowserViewport,
    pub browser_loading: bool,
    pub browser_preview_handle: Option<Handle>,
    pub browser_preview_png: Option<Vec<u8>>,
    pub browser_preview_url: Option<String>,
    pub browser_history: Vec<String>,
    pub browser_error: Option<String>,
    pub browser_inspect_mode: bool,
    pub browser_picked_element: Option<crate::browser::PickedElement>,
    // Skills / Customizations manager
    pub skill_form_open: bool,
    pub skill_name_input: String,
    pub skill_desc_input: String,
    pub skill_notice: Option<String>,
    pub customization_filter: CustomizationFilter,
    pub customization_search: String,
    // Plugins marketplace manager
    pub plugin_search: String,
    pub plugin_install_filter: PluginInstallFilter,
    pub plugin_category: PluginCategory,
    pub plugin_sort: PluginSort,
    pub plugin_form_open: bool,
    pub plugin_name_input: String,
    pub plugin_desc_input: String,
    pub plugin_new_category: PluginCategory,
    pub plugin_notice: Option<String>,
    pub disabled_plugin_ids: Vec<String>,
    // Git commit history in Review
    pub git_history_open: bool,
    pub git_history: Vec<GitCommitSummary>,
    pub git_commit_diff: Option<(String, String)>,
    pub copied_msg_id: Option<usize>,

    state_path: PathBuf,
    dirty_conv_ids: HashSet<usize>,
    window_size: (f32, f32),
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
        let cached_plugins = scan_plugins(
            &active_cwd,
            helpers::default_user_home().as_deref(),
            tucano_plugins_dir().as_deref(),
            &mcp_servers,
            &[],
        );

        let mut app = Self {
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
            fleet_open: false,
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
            context_menu_open: false,
            mention_menu_open: false,
            mention_results: Vec::new(),
            mention_selected: 0,
            mention_search_gen: 0,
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
            cancel_deadlines: HashMap::new(),
            worktree_notice: None,
            external_worktrees: HashMap::new(),
            current_dir: active_cwd.clone(),
            expanded_dirs,
            tree_rows,
            editor_tabs: Vec::new(),
            active_editor_tab: None,
            confirm_close_tab: None,
            editor_notice: None,
            editor_problems_open: false,
            editor_find_open: false,
            editor_find_query: String::new(),
            editor_find_index: 0,
            editor_find_cache: Vec::new(),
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
            cached_plugins,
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
            terminal_history: Vec::new(),
            terminal_history_idx: None,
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
            mcp_kv_content: text_editor::Content::new(),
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
            browser_viewport: crate::browser::BrowserViewport::Desktop,
            browser_preview_viewport: crate::browser::BrowserViewport::Desktop,
            browser_loading: false,
            browser_preview_handle: None,
            browser_preview_png: None,
            browser_preview_url: None,
            browser_history: Vec::new(),
            browser_error: None,
            browser_inspect_mode: false,
            browser_picked_element: None,
            skill_form_open: false,
            skill_name_input: String::new(),
            skill_desc_input: String::new(),
            skill_notice: None,
            customization_filter: CustomizationFilter::All,
            customization_search: String::new(),
            plugin_search: String::new(),
            plugin_install_filter: PluginInstallFilter::All,
            plugin_category: PluginCategory::All,
            plugin_sort: PluginSort::Name,
            plugin_form_open: false,
            plugin_name_input: String::new(),
            plugin_desc_input: String::new(),
            plugin_new_category: PluginCategory::Skills,
            plugin_notice: None,
            disabled_plugin_ids: Vec::new(),
            git_history_open: false,
            git_history: Vec::new(),
            git_commit_diff: None,
            copied_msg_id: None,
            state_path,
            dirty_conv_ids: HashSet::new(),
            window_size: (1280.0, 800.0),
            next_id,
        };

        app.restore_fallback_questions_for_conv(active_conversation_id);

        let initial_proj_path = app
            .projects
            .iter()
            .find(|p| p.id == active_project_id)
            .map(|p| p.path.clone());
        let ext_wt_task = match initial_proj_path {
            Some(path) => Task::perform(list_external_worktrees(path), move |res| {
                Message::ExternalWorktreesLoaded(active_project_id, res.unwrap_or_default())
            }),
            None => Task::none(),
        };

        let task = Task::batch([
            load_git_review_task(active_conversation_id, active_cwd),
            fetch_models_task(),
            fetch_usage_task(),
            app.trigger_page_scan(),
            ext_wt_task,
        ]);
        (app, task)
    }

    pub fn has_any_popup_open(&self) -> bool {
        if self.quick_open {
            return true;
        }
        self.page == Page::Conversation
            && !self.overview_open
            && !self.model_picker_open
            && self.confirm_close_tab.is_none()
            && (self.mention_menu_open || self.slash_menu_open)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let pulse = if self.has_any_running_conv() {
            iced::time::every(std::time::Duration::from_millis(450))
                .map(|_| Message::ActivityPulseTick)
        } else {
            Subscription::none()
        };
        let shortcut_handler: fn(iced::keyboard::Key, iced::keyboard::Modifiers) -> Option<Message> =
            if self.has_any_popup_open() {
                handle_shortcut
            } else {
                handle_shortcut_base
            };
        let mut subs = vec![
            crate::acp::subscription().map(Message::Acp),
            crate::pty::subscription().map(Message::Pty),
            crate::lsp::subscription().map(Message::Lsp),
            crate::control::subscription().map(Message::Control),
            iced::time::every(std::time::Duration::from_secs(30)).map(|_| Message::SchedulerTick),
            iced::window::resize_events()
                .map(|(_id, size)| Message::WindowResized(size.width, size.height)),
            pulse,
            keyboard::on_key_press(shortcut_handler),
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

    pub fn conversation_checkpoint(&self, conv_id: usize) -> Option<String> {
        let conv = self.conversations.iter().find(|c| c.id == conv_id)?;
        let msg = conv
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Agent && (m.streaming || m.work.is_some()))?;
        if let Some(work) = &msg.work {
            if let Some(step) = work.steps.last() {
                let target = step.target.trim();
                let summary = if target.is_empty() {
                    step.verb.clone()
                } else {
                    format!("{} {}", step.verb, target)
                };
                if !summary.trim().is_empty() {
                    return Some(summary);
                }
            }
            if !work.thought.trim().is_empty() {
                return Some("Pensando...".into());
            }
        }
        if msg.streaming {
            Some("Respondendo...".into())
        } else {
            None
        }
    }

    pub fn triage_items(&self) -> Vec<TriageItem> {
        let mut items = Vec::new();
        for conv in &self.conversations {
            let rt = self.conv_runtime(conv.id);
            let has_perm = rt.is_some_and(|r| r.pending_permission.is_some());
            let has_q = rt.is_some_and(|r| r.pending_questions.is_some());
            let running = self.is_conv_running(conv.id);
            let kind = if has_perm {
                Some(TriageKind::Permission)
            } else if has_q {
                Some(TriageKind::Question)
            } else if running {
                Some(TriageKind::Running)
            } else {
                None
            };
            if let Some(kind) = kind {
                let project_name = self
                    .projects
                    .iter()
                    .find(|p| p.id == conv.project_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "Projeto".into());
                let checkpoint = match kind {
                    TriageKind::Permission => rt
                        .and_then(|r| r.pending_permission.as_ref())
                        .map(|p| p.title.clone()),
                    TriageKind::Question => rt
                        .and_then(|r| r.pending_questions.as_ref())
                        .and_then(|pq| pq.questions.get(pq.active_index))
                        .map(|q| q.question.clone()),
                    TriageKind::Running => self.conversation_checkpoint(conv.id),
                };
                items.push(TriageItem {
                    conv_id: conv.id,
                    project_name,
                    title: conv.title.clone(),
                    branch: conv.worktree_branch.clone(),
                    kind,
                    checkpoint,
                });
            }
        }
        items.sort_by_key(|item| (item.kind, item.conv_id));
        items
    }

    pub fn fleet_cards(&self) -> Vec<FleetCard> {
        let mut cards = Vec::new();
        for conv in &self.conversations {
            let rt = self.conv_runtime(conv.id);
            let has_perm = rt.is_some_and(|r| r.pending_permission.is_some());
            let has_q = rt.is_some_and(|r| r.pending_questions.is_some());
            let running = self.is_conv_running(conv.id);
            let has_worktree = conv.worktree_branch.is_some();
            let bucket = classify_fleet_bucket(has_perm, has_q, running, has_worktree);
            let project_name = self
                .projects
                .iter()
                .find(|p| p.id == conv.project_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "Projeto".into());
            let (status_label, checkpoint) = if has_perm {
                (
                    "Permissão".into(),
                    rt.and_then(|r| r.pending_permission.as_ref())
                        .map(|p| p.title.clone()),
                )
            } else if has_q {
                (
                    "Pergunta".into(),
                    rt.and_then(|r| r.pending_questions.as_ref())
                        .and_then(|pq| pq.questions.get(pq.active_index))
                        .map(|q| q.question.clone()),
                )
            } else if running {
                ("Executando".into(), self.conversation_checkpoint(conv.id))
            } else if has_worktree {
                ("Worktree".into(), None)
            } else {
                ("Idle".into(), None)
            };
            cards.push(FleetCard {
                conv_id: conv.id,
                project_name,
                title: conv.title.clone(),
                branch: conv.worktree_branch.clone(),
                bucket,
                status_label,
                checkpoint,
            });
        }
        cards.sort_by_key(|c| (c.bucket, c.conv_id));
        cards
    }

    pub fn attention_count(&self) -> usize {
        self.triage_items()
            .into_iter()
            .filter(|i| matches!(i.kind, TriageKind::Permission | TriageKind::Question))
            .count()
    }

    pub fn untracked_external_worktrees(&self, proj_id: usize) -> Vec<&ExternalWorktree> {
        let Some(list) = self.external_worktrees.get(&proj_id) else {
            return Vec::new();
        };
        let tracked: HashSet<String> = self
            .conversations
            .iter()
            .filter(|c| c.project_id == proj_id)
            .filter_map(|c| {
                c.worktree_path
                    .as_deref()
                    .map(crate::worktree::normalize_path_key)
            })
            .collect();
        list.iter()
            .filter(|wt| !tracked.contains(&crate::worktree::normalize_path_key(&wt.path)))
            .collect()
    }

    pub fn filtered_conversations_for_project(&self, project_id: usize) -> Vec<&Conversation> {
        let q = self.search_query.trim().to_lowercase();
        let mut items: Vec<&Conversation> = self
            .conversations
            .iter()
            .filter(|c| c.project_id == project_id)
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(&q))
            .collect();
        items.sort_by_key(|c| !c.pinned);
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

    pub fn selected_model_parts(&self) -> (String, Option<String>) {
        if self.agy_loading_models && self.agy_families.is_empty() {
            return ("Carregando modelos...".into(), None);
        }
        if let Some(m) = self.selected_model() {
            let effort = m.effort.as_deref().map(|e| effort_label_pt(e).to_string());
            return (m.family.clone(), effort);
        }
        if self.agy_available {
            ("Conectar Antigravity".into(), None)
        } else {
            ("agy indisponível".into(), None)
        }
    }

    pub fn can_nav_back(&self) -> bool {
        self.nav_index > 0
    }

    pub fn can_nav_forward(&self) -> bool {
        self.nav_index + 1 < self.nav_history.len()
    }

    fn alloc_id(&mut self) -> usize {
        self.next_id += 1;
        self.next_id
    }


    fn compute_pty_size(&self) -> (u16, u16) {
        let usable_w = (self.panel_width - 28.0).max(200.0);
        let usable_h = (self.window_size.1 - 190.0).max(160.0);
        let cols = (usable_w / 7.5).floor().clamp(40.0, 300.0) as u16;
        let rows = (usable_h / 18.0).floor().clamp(12.0, 120.0) as u16;
        (cols, rows)
    }

    fn send_pty_resize_for_active(&self) {
        let Some(tx) = &self.pty_tx else {
            return;
        };
        let key = self.active_pty_key();
        if !self.pty_spawned.contains(&key) {
            return;
        }
        let (cols, rows) = self.compute_pty_size();
        let _ = tx.send(PtyCommand::Resize { key, cols, rows });
    }

    fn ensure_pty_for_active(&mut self) {
        let key = self.ensure_default_terminal_tab();
        if self.pty_spawned.contains(&key) {
            return;
        }
        let (cols, rows) = self.compute_pty_size();
        if let Some(tx) = self.pty_tx.clone() {
            let cwd = self.active_cwd();
            self.pty_spawned.insert(key.clone());
            self.pty_buffers.entry(key.clone()).or_default();
            self.pty_notice = None;
            let _ = tx.send(PtyCommand::Spawn {
                key,
                cwd,
                cols,
                rows,
            });
        }
    }

    pub(super) fn mark_conv_dirty(&mut self, conv_id: usize) {
        self.dirty_conv_ids.insert(conv_id);
    }

    fn delete_conv_journal(&self, conv_id: usize) {
        #[cfg(test)]
        {
            delete_conversation_jsonl(&self.state_path, conv_id);
        }
        #[cfg(not(test))]
        {
            if let Err(PersistJob::Delete { path, conv_id }) =
                enqueue_persist_job(PersistJob::Delete {
                    path: self.state_path.clone(),
                    conv_id,
                })
            {
                delete_conversation_jsonl(&path, conv_id);
            }
        }
    }

    fn build_persisted_state(&self) -> PersistedState {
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

        PersistedState {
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
        }
    }

    fn persist_state(&mut self) {
        let state = self.build_persisted_state();
        let dirty: Vec<usize> = self.dirty_conv_ids.drain().collect();
        let path = self.state_path.clone();

        #[cfg(test)]
        {
            if let Err(e) = save_state_incremental(&path, &state, &dirty) {
                self.composer_notice = Some(format!("Falha ao salvar estado: {}", e));
            }
        }

        #[cfg(not(test))]
        {
            if let Err(PersistJob::Save { path, state, dirty }) =
                enqueue_persist_job(PersistJob::Save {
                    path,
                    state: Box::new(state),
                    dirty,
                })
            {
                if let Err(e) = save_state_incremental(&path, &state, &dirty) {
                    self.composer_notice = Some(format!("Falha ao salvar estado: {}", e));
                }
            }
        }
    }

    fn rebuild_tree(&mut self) {
        let root = self.active_cwd();
        self.tree_rows = build_visible_tree(&root, &self.expanded_dirs, 500);
    }

    pub(super) fn teardown_workspace_resources(&mut self, wt_path: &Path) {
        let wt_exact = normalize_path_key(wt_path);
        let wt_prefix = format!("{}#", wt_exact);
        let matches_wt_pty_key = |k: &str| {
            let norm = normalize_path_key(Path::new(k));
            norm == wt_exact || norm.starts_with(&wt_prefix)
        };

        let mut pty_keys: HashSet<String> = HashSet::new();
        pty_keys.insert(wt_path.to_string_lossy().into_owned());

        self.terminal_tabs.retain(|t| {
            let drop_tab = normalize_path_key(&t.cwd) == wt_exact || matches_wt_pty_key(&t.pty_key);
            if drop_tab {
                pty_keys.insert(t.pty_key.clone());
            }
            !drop_tab
        });
        self.active_terminal_tab
            .retain(|cwd, _| normalize_path_key(cwd) != wt_exact);

        for k in &self.pty_spawned {
            if matches_wt_pty_key(k) {
                pty_keys.insert(k.clone());
            }
        }
        for k in self.pty_buffers.keys() {
            if matches_wt_pty_key(k) {
                pty_keys.insert(k.clone());
            }
        }
        for k in self.pty_active_gen.keys() {
            if matches_wt_pty_key(k) {
                pty_keys.insert(k.clone());
            }
        }

        self.pty_spawned.retain(|k| !matches_wt_pty_key(k));
        self.pty_buffers.retain(|k, _| !matches_wt_pty_key(k));
        self.pty_active_gen.retain(|k, _| !matches_wt_pty_key(k));

        if let Some(tx) = &self.pty_tx {
            for key in pty_keys {
                let _ = tx.send(PtyCommand::Close { key });
            }
        }

        let wt_worker_keys: Vec<String> = self
            .conversations
            .iter()
            .filter(|c| {
                c.worktree_path
                    .as_deref()
                    .is_some_and(|p| normalize_path_key(p) == wt_exact)
            })
            .map(|c| worktree_worker_key(c.id))
            .collect();
        for worker_key in wt_worker_keys {
            self.send_acp(AcpCommand::CloseWorker { worker_key });
        }

        self.lsp_statuses
            .retain(|(_, root), _| !path_is_within(root, wt_path));
        self.lsp_diagnostics
            .retain(|path, _| !path_is_within(path, wt_path));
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
        self.fleet_open = false;
        self.model_picker_open = false;
        self.context_menu_open = false;
        self.mention_menu_open = false;
        self.slash_menu_open = false;
        self.confirm_close_tab = None;
    }

    pub(super) fn attach_image_path(&mut self, file: PathBuf) {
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

    pub(super) fn attach_file_or_image_path(&mut self, file: PathBuf) {
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
            self.attach_image_path(file);
            return;
        }
        let start_dir = self.active_cwd();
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
        self.composer_notice = None;
    }

    pub(super) fn attach_folder_path(&mut self, dir: PathBuf) {
        let start_dir = self.active_cwd();
        let display = if dir == start_dir {
            ".".to_string()
        } else {
            dir.strip_prefix(&start_dir)
                .unwrap_or(&dir)
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_string()
        };
        let display = if display.is_empty() {
            dir.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(".")
                .to_string()
        } else {
            display
        };
        if !self.composer_input.is_empty() && !self.composer_input.ends_with(' ') {
            self.composer_input.push(' ');
        }
        self.composer_input.push('@');
        self.composer_input.push_str(&display);
        self.composer_input.push_str("/ ");
        let target = MentionTarget::Directory(dir, display);
        if !self.composer_mentions.contains(&target) {
            self.composer_mentions.push(target);
        }
        self.composer_notice = None;
    }


    pub fn refresh_plugins(&mut self) {
        let cwd = self.active_cwd();
        self.cached_plugins = scan_plugins(
            &cwd,
            helpers::default_user_home().as_deref(),
            tucano_plugins_dir().as_deref(),
            &self.mcp_servers,
            &self.disabled_plugin_ids,
        );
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
        self.restore_fallback_questions_for_conv(conv_id);
        self.ensure_session_for_active();
        self.persist_state();
        Task::batch([
            self.trigger_review_refresh(),
            self.trigger_page_scan(),
            search_task,
        ])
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
                        if self.panel_tab == PanelTab::Terminal {
                            self.send_pty_resize_for_active();
                        }
                        self.persist_state();
                    }
                }
            }
            Message::WindowResized(w, h) => {
                self.window_size = (w, h);
                if self.panel_open && self.panel_tab == PanelTab::Terminal {
                    self.send_pty_resize_for_active();
                }
            }
            Message::ToggleOverview => {
                let next = !self.overview_open;
                if next {
                    self.close_all_overlays();
                }
                self.overview_open = next;
            }
            Message::ToggleFleet => {
                let next = !self.fleet_open;
                if next {
                    self.close_all_overlays();
                }
                self.fleet_open = next;
            }
            Message::OpenFleetCard(conv_id) => {
                self.fleet_open = false;
                self.page = Page::Conversation;
                return self.update(Message::SelectConversation(conv_id));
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
                if page == Page::Plugins {
                    self.refresh_plugins();
                    return Task::none();
                }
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
                } else if tab == PanelTab::Browser {
                    let trimmed = self.browser_url.trim();
                    if trimmed.is_empty() || trimmed == "https://antigravity.google" {
                        if let Some(suggested) = self.suggest_browser_url() {
                            self.browser_url = suggested;
                        }
                    }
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
                let mut expanded_path = None;
                if let Some(proj) = self.projects.iter_mut().find(|p| p.id == proj_id) {
                    proj.expanded = !proj.expanded;
                    if proj.expanded {
                        expanded_path = Some(proj.path.clone());
                    }
                }
                self.persist_state();
                if let Some(path) = expanded_path {
                    return Task::perform(list_external_worktrees(path), move |res| {
                        Message::ExternalWorktreesLoaded(proj_id, res.unwrap_or_default())
                    });
                }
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
                self.copied_msg_id = None;
                self.composer_input.clear();
                self.composer_images.clear();
                self.composer_mentions.clear();
                self.renaming_conversation_id = None;
                self.rename_conversation_input.clear();
                self.confirm_delete_conversation = None;
                self.confirm_discard_file = None;
                self.active_comment_target = None;
                self.active_comment_draft.clear();
                self.close_all_overlays();
                self.current_dir = self.active_cwd();
                self.expanded_dirs.clear();
                self.rebuild_tree();
                if self.panel_tab == PanelTab::Terminal {
                    self.ensure_pty_for_active();
                }
                self.ensure_session_for_active();
                self.persist_state();
                return Task::batch([
                    self.trigger_review_refresh(),
                    self.trigger_page_scan(),
                ]);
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
                self.mark_conv_dirty(new_conv_id);
                self.push_nav(new_conv_id);
                self.page = Page::Conversation;
                self.copied_msg_id = None;
                self.renaming_conversation_id = None;
                self.rename_conversation_input.clear();
                self.confirm_delete_conversation = None;
                self.confirm_discard_file = None;
                self.active_comment_target = None;
                self.active_comment_draft.clear();
                self.close_all_overlays();
                self.current_dir = self.active_cwd();
                self.expanded_dirs.clear();
                self.rebuild_tree();
                if self.panel_tab == PanelTab::Terminal {
                    self.ensure_pty_for_active();
                }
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
                return Task::batch([
                    self.trigger_review_refresh(),
                    self.trigger_page_scan(),
                ]);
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
                        c.worktree_branch.clone(),
                        c.agy_conversation_id.clone(),
                    )
                });
                let Some((deleted_proj_id, wt_path_opt, wt_branch_opt, agy_sid_opt)) = conv_info
                else {
                    return Task::none();
                };
                let removed_wt = wt_path_opt.is_some();
                let worker_key = if removed_wt {
                    worktree_worker_key(conv_id)
                } else {
                    MAIN_WORKER.into()
                };
                let mut wt_remove_task = Task::none();
                if let Some(wt_path) = wt_path_opt {
                    self.teardown_workspace_resources(&wt_path);
                    if let Some(proj) =
                        self.projects.iter().find(|p| p.id == deleted_proj_id).cloned()
                    {
                        wt_remove_task = Task::perform(
                            remove_worktree_with_retry(proj.path, wt_path, wt_branch_opt, true),
                            |_| Message::Noop,
                        );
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
                    self.loaded_sessions.remove(&(worker_key.clone(), sid));
                }
                if removed_wt {
                    self.loaded_sessions.retain(|(wk, _)| wk != &worker_key);
                }
                self.runtimes.remove(&conv_id);
                self.cancel_deadlines.remove(&conv_id);
                self.dirty_conv_ids.remove(&conv_id);
                self.delete_conv_journal(conv_id);

                if self.conversations.len() <= 1 {
                    let now = Local::now();
                    let reset_id = if let Some(c) = self.conversations.first_mut() {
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
                        Some(c.id)
                    } else {
                        None
                    };
                    if let Some(rid) = reset_id {
                        self.mark_conv_dirty(rid);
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
                            wt_remove_task,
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
                            return Task::batch([
                                wt_remove_task,
                                self.switch_to_conversation(next_cid, false),
                            ]);
                        }
                        self.nav_index = new_index.min(self.nav_history.len() - 1);
                        let at_cursor = self.nav_history.get(self.nav_index) == Some(&next_cid);
                        return Task::batch([
                            wt_remove_task,
                            self.switch_to_conversation(next_cid, !at_cursor),
                        ]);
                    }
                } else {
                    self.nav_index = new_index.min(self.nav_history.len().saturating_sub(1));
                }
                self.persist_state();
                if removed_wt {
                    return wt_remove_task;
                }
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
                    self.mark_conv_dirty(conv_id);
                    let notice = match info.bootstrap.summary() {
                        Some(summary) => format!("Worktree criado: {} ({})", info.branch, summary),
                        None => format!("Worktree criado: {}", info.branch),
                    };
                    self.worktree_notice = Some(notice);
                    let setup_cmd = info.bootstrap.setup_command.clone();
                    let switch_task = self.switch_to_conversation(conv_id, true);
                    if let Some(cmd) = setup_cmd {
                        self.ensure_pty_for_active();
                        let pty_key = self.active_pty_key();
                        if let Some(tx) = &self.pty_tx {
                            let _ = tx.send(PtyCommand::Write {
                                key: pty_key,
                                data: format!("{}\r\n", cmd).into_bytes(),
                            });
                        }
                    }
                    return switch_task;
                }
                Err(err) => {
                    self.worktree_notice = Some(format!("Erro worktree: {}", err));
                }
            },
            Message::ExternalWorktreesLoaded(proj_id, list) => {
                self.external_worktrees.insert(proj_id, list);
            }
            Message::ImportExternalWorktree(proj_id, wt) => {
                let target_key = crate::worktree::normalize_path_key(&wt.path);
                if let Some(existing) = self.conversations.iter().find(|c| {
                    c.project_id == proj_id
                        && c.worktree_path
                            .as_deref()
                            .is_some_and(|p| crate::worktree::normalize_path_key(p) == target_key)
                }) {
                    let id = existing.id;
                    return self.switch_to_conversation(id, true);
                }
                let conv_id = self.alloc_id();
                let label = wt
                    .branch
                    .as_deref()
                    .map(|b| b.strip_prefix("tucano/").unwrap_or(b).to_string())
                    .or_else(|| {
                        wt.path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(ToString::to_string)
                    })
                    .unwrap_or_else(|| "externo".into());
                let now = Local::now();
                let conv = Conversation {
                    id: conv_id,
                    project_id: proj_id,
                    agy_conversation_id: None,
                    worktree_path: Some(wt.path.clone()),
                    worktree_branch: wt.branch.clone(),
                    title: format!("wt: {}", label),
                    created: now,
                    updated_at: Some(now.timestamp()),
                    pinned: false,
                    messages: Vec::new(),
                    artifacts: Vec::new(),
                    active_artifact: None,
                };
                self.conversations.insert(0, conv);
                self.mark_conv_dirty(conv_id);
                self.worktree_notice = Some(format!("Worktree importado: {}", label));
                return self.switch_to_conversation(conv_id, true);
            }
            Message::JumpToNextAttention => {
                let items: Vec<usize> = self
                    .triage_items()
                    .into_iter()
                    .filter(|i| matches!(i.kind, TriageKind::Permission | TriageKind::Question))
                    .map(|i| i.conv_id)
                    .collect();
                if items.is_empty() {
                    return Task::none();
                }
                let next_id = items
                    .iter()
                    .position(|&id| id == self.active_conversation_id)
                    .map(|idx| items[(idx + 1) % items.len()])
                    .unwrap_or(items[0]);
                return self.switch_to_conversation(next_id, true);
            }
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
                self.teardown_workspace_resources(&wt_path);
                self.worktree_notice = Some("Removendo worktree...".into());
                return Task::perform(
                    remove_worktree_with_retry(proj.path, wt_path, conv.worktree_branch, true),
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
                    self.mark_conv_dirty(conv_id);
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
                    self.mark_conv_dirty(conv_id);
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
                            self.mark_conv_dirty(conv_id);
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
                let now = Instant::now();
                let expired: Vec<usize> = self
                    .cancel_deadlines
                    .iter()
                    .filter_map(|(&cid, &deadline)| (now >= deadline).then_some(cid))
                    .collect();
                let mut released_any = false;
                for cid in expired {
                    self.cancel_deadlines.remove(&cid);
                    if let Some(rt) = self.runtimes.get_mut(&cid) {
                        if rt.running && rt.cancel_requested {
                            rt.running = false;
                            rt.cancel_requested = false;
                            rt.pending_permission = None;
                            let elapsed = rt
                                .turn_started
                                .take()
                                .map(|t| t.elapsed().as_secs_f32())
                                .unwrap_or(0.01);
                            rt.active_agent_msg_id = None;
                            if let Some(conv) = self.conversations.iter_mut().find(|c| c.id == cid)
                            {
                                for msg in &mut conv.messages {
                                    if msg.streaming {
                                        msg.streaming = false;
                                        if let Some(w) = msg.work.as_mut() {
                                            w.seconds = elapsed.max(0.01);
                                        }
                                        if msg.text.trim().is_empty() {
                                            msg.text =
                                                "Cancelamento expirou; turno liberado localmente."
                                                    .into();
                                        }
                                    }
                                }
                                conv.updated_at = Some(Local::now().timestamp());
                            }
                            self.dirty_conv_ids.insert(cid);
                            released_any = true;
                        }
                    }
                }
                if released_any {
                    self.composer_notice =
                        Some("Cancelamento expirou; turno liberado localmente.".into());
                    self.persist_state();
                }
            }
            Message::ComposerChanged(v) => {
                self.composer_input = v;
                self.composer_notice = None;
                return self.refresh_composer_popups();
            }
            Message::ToggleContextMenu => {
                let next = !self.context_menu_open;
                if next {
                    self.close_all_overlays();
                }
                self.context_menu_open = next;
            }
            Message::AttachFileToComposer => {
                self.context_menu_open = false;
                let start_dir = self.active_cwd();
                if let Some(files) = rfd::FileDialog::new()
                    .set_directory(&start_dir)
                    .set_title("Adicionar arquivos ou imagens ao contexto")
                    .pick_files()
                {
                    for file in files {
                        self.attach_file_or_image_path(file);
                    }
                }
            }
            Message::AttachFolderToComposer => {
                self.context_menu_open = false;
                let start_dir = self.active_cwd();
                if let Some(dir) = rfd::FileDialog::new()
                    .set_directory(&start_dir)
                    .set_title("Adicionar pasta ao contexto")
                    .pick_folder()
                {
                    self.attach_folder_path(dir);
                }
            }
            Message::TriggerComposerMentions => {
                self.context_menu_open = false;
                if !self.composer_input.ends_with('@') {
                    if !self.composer_input.is_empty() && !self.composer_input.ends_with(' ') {
                        self.composer_input.push(' ');
                    }
                    self.composer_input.push('@');
                }
                let popup_task = self.refresh_composer_popups();
                return Task::batch([popup_task, text_input::focus(composer_input_id())]);
            }
            Message::TriggerComposerActions => {
                self.context_menu_open = false;
                let popup_task = if self.composer_input.trim().is_empty() {
                    self.composer_input = "/".into();
                    self.refresh_composer_popups()
                } else if self.composer_input.starts_with('/') && !self.composer_input.contains(' ') {
                    self.refresh_composer_popups()
                } else {
                    self.slash_results = SLASH_COMMANDS.to_vec();
                    self.slash_menu_open = !self.slash_results.is_empty();
                    self.slash_selected = 0;
                    self.mention_menu_open = false;
                    self.mention_search_gen = self.mention_search_gen.wrapping_add(1);
                    Task::none()
                };
                return Task::batch([popup_task, text_input::focus(composer_input_id())]);
            }
            Message::ContextActionBrowser => {
                self.context_menu_open = false;
                if self.browser_preview_png.is_some() {
                    return self.update(Message::AttachBrowserPreviewToChat);
                } else {
                    self.page = Page::Conversation;
                    self.panel_open = true;
                    self.panel_tab = PanelTab::Browser;
                    self.composer_notice = Some(
                        "Capture uma página na aba Navegador para anexá-la ao chat.".into(),
                    );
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
            Message::MentionSearchLoaded(gen, query, files) => {
                if self.mention_search_gen != gen {
                    return Task::none();
                }
                let still_active = self
                    .composer_input
                    .split_whitespace()
                    .last()
                    .is_some_and(|tok| {
                        !self.composer_input.ends_with(' ')
                            && tok.starts_with('@')
                            && tok[1..] == query
                    });
                if !still_active {
                    return Task::none();
                }
                let q_low = query.to_ascii_lowercase();
                let mut items = self.build_mention_prefix_items(&q_low);
                for fm in files {
                    items.push(MentionItem {
                        label: format!("@{}", fm.rel_path),
                        detail: "Arquivo do workspace".into(),
                        target: MentionTarget::File(fm.path, fm.rel_path),
                    });
                }
                self.mention_results = items;
                self.mention_menu_open = !self.mention_results.is_empty();
                self.mention_selected = 0;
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
                } else if self.editor_find_open {
                    self.editor_find_open = false;
                } else if self.quick_open {
                    self.quick_open = false;
                } else if self.context_menu_open {
                    self.context_menu_open = false;
                } else if self.mention_menu_open {
                    self.mention_menu_open = false;
                } else if self.slash_menu_open {
                    self.slash_menu_open = false;
                } else if self.model_picker_open {
                    self.model_picker_open = false;
                } else if self.overview_open {
                    self.overview_open = false;
                } else if self.lsp_rename_open
                    || self.lsp_hover_text.is_some()
                    || !self.lsp_completions.is_empty()
                {
                    self.lsp_rename_open = false;
                    self.lsp_hover_text = None;
                    self.lsp_completions.clear();
                    self.lsp_completion_selected = 0;
                } else {
                    self.dismiss_active_questions();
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
                    self.cancel_deadlines.remove(&cid);
                    let mut elapsed = 0.01f32;
                    if let Some(rt) = self.runtimes.get_mut(&cid) {
                        rt.running = false;
                        rt.cancel_requested = false;
                        elapsed = rt
                            .turn_started
                            .take()
                            .map(|t| t.elapsed().as_secs_f32())
                            .unwrap_or(0.01);
                        rt.active_agent_msg_id = None;
                        rt.pending_permission = None;
                    }
                    if let Some(conv) = self.active_conversation_mut() {
                        for msg in &mut conv.messages {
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
                        conv.updated_at = Some(Local::now().timestamp());
                    }
                    self.mark_conv_dirty(cid);
                    self.persist_state();
                } else if let Some(rt) = self.runtimes.get_mut(&cid) {
                    rt.pending_permission = None;
                    if rt.running {
                        self.cancel_deadlines
                            .insert(cid, Instant::now() + Duration::from_secs(10));
                    }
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
            Message::QuestionSelectOption(q_idx, opt_idx) => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    let should_auto_advance = pq
                        .questions
                        .get(q_idx)
                        .is_some_and(|q| !q.is_multi_select)
                        && pq.questions.len() > 1;
                    pq.toggle_option(q_idx, opt_idx);
                    if should_auto_advance {
                        if let Some(next) = pq.next_unanswered_after(q_idx) {
                            pq.active_index = next;
                        }
                    }
                }
            }
            Message::QuestionToggleOther(q_idx) => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    pq.toggle_other(q_idx);
                }
            }
            Message::QuestionOtherChanged(q_idx, value) => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    pq.set_other_text(q_idx, value);
                }
            }
            Message::QuestionNavigate(idx) => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    if !pq.questions.is_empty() {
                        pq.active_index = idx.min(pq.questions.len() - 1);
                    }
                }
            }
            Message::QuestionPrev => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    pq.active_index = pq.active_index.saturating_sub(1);
                }
            }
            Message::QuestionNext => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    if pq.active_index + 1 < pq.questions.len() {
                        pq.active_index += 1;
                    }
                }
            }
            Message::QuestionToggleCollapse => {
                let cid = self.active_conversation_id;
                if let Some(pq) = self
                    .runtimes
                    .get_mut(&cid)
                    .and_then(|rt| rt.pending_questions.as_mut())
                {
                    pq.collapsed = !pq.collapsed;
                }
            }
            Message::SubmitQuestions => {
                let cid = self.active_conversation_id;
                let submitted = self.runtimes.get_mut(&cid).and_then(|rt| {
                    let can = rt
                        .pending_questions
                        .as_ref()
                        .is_some_and(PendingQuestions::can_submit);
                    if !can {
                        return None;
                    }
                    let pq = rt.pending_questions.take()?;
                    if pq.source_msg_id.is_some() {
                        rt.dismissed_question_msg_id = pq.source_msg_id;
                    }
                    Some(pq.format_answers_prompt())
                });
                if let Some(prompt) = submitted {
                    return self.dispatch_prompt_for_conv(cid, prompt, Vec::new(), Vec::new());
                }
            }
            Message::DismissQuestions => {
                self.dismiss_active_questions();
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
            Message::CycleEffort => {
                let options: Vec<String> = self
                    .selected_family()
                    .map(|fam| {
                        fam.variants
                            .iter()
                            .filter_map(|v| v.effort.clone())
                            .collect::<Vec<String>>()
                    })
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| {
                        vec![
                            "Low".into(),
                            "Medium".into(),
                            "High".into(),
                            "XHigh".into(),
                        ]
                    });
                let next = options
                    .iter()
                    .position(|e| e.eq_ignore_ascii_case(&self.agy_selected_effort))
                    .map(|idx| options[(idx + 1) % options.len()].clone())
                    .unwrap_or_else(|| options[0].clone());
                self.composer_notice = Some(format!("Esforço: {}", effort_label_pt(&next)));
                return self.update(Message::SelectEffort(next));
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
                    let is_exact = SLASH_COMMANDS
                        .iter()
                        .any(|item| item.immediate && item.command.eq_ignore_ascii_case(t));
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
                if is_edit && self.active_editor_tab == Some(tab_id) {
                    self.refresh_editor_find_cache();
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
                    self.refresh_editor_find_cache();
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
                    return Task::batch([
                        self.trigger_quick_open_search(),
                        text_input::focus(quick_open_input_id()),
                    ]);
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
            Message::DraftCommitWithAgent => {
                let cid = self.active_conversation_id;
                let prompt = "Sugira uma mensagem de commit concisa (Conventional Commits em português) e um resumo curto de PR com base no @diff atual.".to_string();
                return self.dispatch_prompt_for_conv(
                    cid,
                    prompt,
                    Vec::new(),
                    vec![MentionTarget::GitDiff],
                );
            }
            Message::GitCreatePr => {
                let cwd = self.active_cwd();
                let cid = self.active_conversation_id;
                self.git_action_notice = Some("Criando Pull Request via gh CLI...".into());
                return Task::perform(create_github_pr(cwd), move |res| {
                    Message::GitPrCreated(cid, res)
                });
            }
            Message::GitCheckCi => {
                let cwd = self.active_cwd();
                let cid = self.active_conversation_id;
                self.git_action_notice = Some("Consultando checks de CI via gh...".into());
                return Task::perform(
                    crate::worktree::fetch_failed_pr_checks(cwd),
                    move |res| Message::GitCiChecked(cid, res),
                );
            }
            Message::GitCiChecked(cid, res) => {
                if self.active_conversation_id == cid {
                    match res {
                        Ok(failed) if failed.is_empty() => {
                            self.git_action_notice = Some("CI verde: nenhum check falhando.".into());
                        }
                        Ok(failed) => {
                            let prompt = format!(
                                "Corrija as falhas de CI abaixo neste PR:\n{}",
                                failed.join("\n")
                            );
                            self.git_action_notice = Some(format!(
                                "{} check(s) falhando — prompt enviado ao agente.",
                                failed.len()
                            ));
                            return self.dispatch_prompt_for_conv(
                                cid,
                                prompt,
                                Vec::new(),
                                Vec::new(),
                            );
                        }
                        Err(err) => {
                            self.git_action_notice = Some(format!("Erro CI: {}", err));
                        }
                    }
                }
            }
            Message::GitPrCreated(cid, res) => {
                if self.active_conversation_id == cid {
                    match res {
                        Ok(url) => {
                            self.git_action_notice = Some(format!("PR criado: {}", url));
                        }
                        Err(err) => {
                            self.git_action_notice = Some(format!("Erro PR: {}", err));
                        }
                    }
                }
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
                self.terminal_history_idx = None;
            }
            Message::ToggleEditorFind => {
                if self.panel_open && self.panel_tab == PanelTab::Editor && self.active_editor_tab.is_some() {
                    self.editor_find_open = !self.editor_find_open;
                    if self.editor_find_open {
                        self.refresh_editor_find_cache();
                        self.focus_editor_find_match();
                        return text_input::focus(editor_find_input_id());
                    }
                }
            }
            Message::EditorFindQueryChanged(q) => {
                self.editor_find_query = q;
                self.editor_find_index = 0;
                self.refresh_editor_find_cache();
                self.focus_editor_find_match();
            }
            Message::EditorFindNext => {
                let count = self.editor_find_matches_cached().len();
                if count > 0 {
                    self.editor_find_index = (self.editor_find_index + 1) % count;
                    self.focus_editor_find_match();
                }
            }
            Message::EditorFindPrev => {
                let count = self.editor_find_matches_cached().len();
                if count > 0 {
                    self.editor_find_index = if self.editor_find_index == 0 {
                        count - 1
                    } else {
                        self.editor_find_index - 1
                    };
                    self.focus_editor_find_match();
                }
            }
            Message::CloseEditorFind => {
                self.editor_find_open = false;
            }
            Message::RunTermCommand => {
                let cmd = self.term_input.trim().to_string();
                if cmd.is_empty() {
                    return Task::none();
                }
                if self.terminal_history.last().map(String::as_str) != Some(cmd.as_str()) {
                    self.terminal_history.push(cmd.clone());
                    if self.terminal_history.len() > 100 {
                        self.terminal_history.remove(0);
                    }
                }
                self.terminal_history_idx = None;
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
            Message::TerminalHistoryPrev => {
                if self.terminal_history.is_empty() {
                    return Task::none();
                }
                let next_idx = match self.terminal_history_idx {
                    None => self.terminal_history.len() - 1,
                    Some(i) => i.saturating_sub(1),
                };
                self.terminal_history_idx = Some(next_idx);
                self.term_input = self.terminal_history[next_idx].clone();
            }
            Message::TerminalHistoryNext => {
                if let Some(i) = self.terminal_history_idx {
                    if i + 1 < self.terminal_history.len() {
                        self.terminal_history_idx = Some(i + 1);
                        self.term_input = self.terminal_history[i + 1].clone();
                    } else {
                        self.terminal_history_idx = None;
                        self.term_input.clear();
                    }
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
                        self.refresh_editor_find_cache();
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
                self.refresh_editor_find_cache();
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
                    return text_input::focus(lsp_rename_input_id());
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
                self.mcp_kv_content = text_editor::Content::new();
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
                            self.mcp_kv_content = text_editor::Content::with_text(&self.mcp_kv_input);
                        }
                        McpTransport::Http { url, headers } => {
                            self.mcp_transport_is_http = true;
                            self.mcp_command_input.clear();
                            self.mcp_args_input.clear();
                            self.mcp_url_input = url;
                            self.mcp_kv_input = format_kv_lines(&headers);
                            self.mcp_kv_content = text_editor::Content::with_text(&self.mcp_kv_input);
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
                self.mcp_kv_content = text_editor::Content::with_text(&v);
                self.mcp_kv_input = v;
            }
            Message::McpKvAction(action) => {
                self.mcp_kv_content.perform(action);
                self.mcp_kv_input = self.mcp_kv_content.text();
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
            Message::SetBrowserViewport(vp) => {
                self.browser_viewport = vp;
            }
            Message::OpenExternalUrl => {
                let raw = self.browser_url.trim().to_string();
                if let Ok(url) = crate::browser::normalize_url(&raw) {
                    open_in_browser(&url);
                }
            }
            Message::CaptureBrowserPreview => {
                let url = self.browser_url.clone();
                let viewport = self.browser_viewport;
                self.browser_loading = true;
                self.browser_error = None;
                return Task::perform(
                    crate::browser::capture_page_preview(url, viewport),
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
                        self.browser_preview_viewport = cap.viewport;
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
            Message::ToggleBrowserInspectMode => {
                self.browser_inspect_mode = !self.browser_inspect_mode;
                if !self.browser_inspect_mode {
                    self.browser_picked_element = None;
                }
            }
            Message::InspectBrowserPoint(rel_x, rel_y) => {
                if self.browser_loading {
                    return Task::none();
                }
                let url = self
                    .browser_preview_url
                    .clone()
                    .unwrap_or_else(|| self.browser_url.clone());
                let viewport = self.browser_preview_viewport;
                let (x, y) = crate::browser::map_click_to_viewport(rel_x, rel_y, viewport);
                self.browser_loading = true;
                self.browser_error = None;
                return Task::perform(
                    crate::browser::inspect_element_at(url, viewport, x, y),
                    Message::BrowserElementInspected,
                );
            }
            Message::BrowserElementInspected(res) => {
                self.browser_loading = false;
                match res {
                    Ok((cap, el)) => {
                        let handle = Handle::from_bytes(cap.png_bytes.clone());
                        self.browser_preview_url = Some(cap.url);
                        self.browser_preview_viewport = cap.viewport;
                        self.browser_preview_handle = Some(handle);
                        self.browser_preview_png = Some(cap.png_bytes);
                        self.browser_picked_element = Some(el);
                        self.browser_error = None;
                    }
                    Err(e) => {
                        self.browser_error = Some(e);
                    }
                }
            }
            Message::AttachPickedElementToChat => {
                let Some(el) = self.browser_picked_element.clone() else {
                    return Task::none();
                };
                let url = self
                    .browser_preview_url
                    .clone()
                    .unwrap_or_else(|| self.browser_url.clone());
                let block = crate::browser::format_picked_element_prompt(&url, &el);
                if self.composer_input.trim().is_empty() {
                    self.composer_input = block;
                } else {
                    self.composer_input.push_str("\n\n");
                    self.composer_input.push_str(&block);
                }
                if let Some(bytes) = self.browser_preview_png.clone() {
                    let id = self.alloc_id();
                    let handle = Handle::from_bytes(bytes.clone());
                    self.composer_images.push(AttachedImage {
                        id,
                        name: format!("elemento-{}.png", el.tag),
                        mime_type: "image/png".into(),
                        bytes,
                        handle,
                    });
                }
                self.page = Page::Conversation;
                self.composer_notice = Some(format!(
                    "Elemento '{}' e print enviados ao chat.",
                    el.selector
                ));
            }
            Message::ClearPickedElement => {
                self.browser_picked_element = None;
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
            Message::RefreshPlugins => {
                self.refresh_plugins();
            }
            Message::PluginSearchChanged(q) => {
                self.plugin_search = q;
            }
            Message::SetPluginInstallFilter(filter) => {
                self.plugin_install_filter = filter;
            }
            Message::SetPluginCategory(cat) => {
                self.plugin_category = cat;
            }
            Message::CyclePluginSort => {
                self.plugin_sort = self.plugin_sort.next();
            }
            Message::TogglePluginForm => {
                self.plugin_form_open = !self.plugin_form_open;
                self.plugin_notice = None;
            }
            Message::PluginNameChanged(v) => {
                self.plugin_name_input = v;
            }
            Message::PluginDescChanged(v) => {
                self.plugin_desc_input = v;
            }
            Message::PluginNewCategoryChanged(cat) => {
                self.plugin_new_category = cat;
            }
            Message::CreatePluginScaffold => {
                let cwd = self.active_cwd();
                match create_plugin_scaffold(
                    &cwd,
                    &self.plugin_name_input,
                    &self.plugin_desc_input,
                    self.plugin_new_category,
                ) {
                    Ok(manifest_path) => {
                        self.plugin_notice = Some(format!(
                            "Plugin criado em {}",
                            manifest_path
                                .parent()
                                .unwrap_or(&manifest_path)
                                .display()
                        ));
                        self.plugin_name_input.clear();
                        self.plugin_desc_input.clear();
                        self.plugin_form_open = false;
                        self.refresh_plugins();
                        self.open_file_in_editor(manifest_path, Some(1));
                    }
                    Err(err) => {
                        self.plugin_notice = Some(err);
                    }
                }
            }
            Message::TogglePluginEnabled(id) => {
                if let Some(pos) = self.disabled_plugin_ids.iter().position(|x| x == &id) {
                    self.disabled_plugin_ids.remove(pos);
                } else {
                    self.disabled_plugin_ids.push(id);
                }
                self.refresh_plugins();
            }
            Message::OpenPluginFile(path) => {
                self.page = Page::Conversation;
                self.open_file_in_editor(path, Some(1));
            }
            Message::ClearPluginNotice => {
                self.plugin_notice = None;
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
        self.mark_conv_dirty(id);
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
        if task_clone.prompt.trim().is_empty() {
            return Task::none();
        }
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
        self.mark_conv_dirty(conv_id);
        self.page = Page::Conversation;

        let task_mode = Mode::from_acp_id(&task_clone.mode);
        let dispatch_task = self.dispatch_prompt_inner(
            conv_id,
            task_clone.prompt,
            Vec::new(),
            Vec::new(),
            Some(task_mode),
            false,
        );
        let started = self.runtimes.get(&conv_id).is_some_and(|r| r.running);
        let status = if started {
            "Disparado"
        } else if !self.agy_available {
            "CLI agy indisponível"
        } else {
            "Não disparado"
        };

        if let Some(slot) = self.scheduled_tasks.iter_mut().find(|t| t.id == task_id) {
            slot.last_run = Some(now.format("%d/%m %H:%M").to_string());
            slot.last_triggered_minute = Some(minute_key(now));
            slot.last_status = Some(status.into());
            slot.last_conversation_id = Some(conv_id);
        }
        self.persist_state();

        dispatch_task
    }

}
