use super::*;
use crate::storage::save_state_to;
use iced::keyboard::{key::Named, Key, Modifiers};
use std::path::Path;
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
    let corrupt_backup = td.path.join("state.json.corrupt");
    assert!(corrupt_backup.exists());
    assert_eq!(
        std::fs::read_to_string(&corrupt_backup).unwrap(),
        "{broken json"
    );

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
            viewport: crate::browser::BrowserViewport::Desktop,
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

#[test]
fn terminal_history_prev_next_and_dedup() {
    let dir = TestDir::new("term-hist");
    let mut app = test_app(&dir.path);

    let _ = app.update(Message::TermInputChanged("cargo check".into()));
    let _ = app.update(Message::RunTermCommand);
    let _ = app.update(Message::TermInputChanged("cargo check".into()));
    let _ = app.update(Message::RunTermCommand);
    let _ = app.update(Message::TermInputChanged("git status".into()));
    let _ = app.update(Message::RunTermCommand);

    assert_eq!(app.terminal_history, vec!["cargo check", "git status"]);
    assert!(app.term_input.is_empty());

    let _ = app.update(Message::TerminalHistoryPrev);
    assert_eq!(app.term_input, "git status");
    let _ = app.update(Message::TerminalHistoryPrev);
    assert_eq!(app.term_input, "cargo check");
    let _ = app.update(Message::TerminalHistoryPrev);
    assert_eq!(app.term_input, "cargo check");

    let _ = app.update(Message::TerminalHistoryNext);
    assert_eq!(app.term_input, "git status");
    let _ = app.update(Message::TerminalHistoryNext);
    assert_eq!(app.term_input, "");
    assert_eq!(app.terminal_history_idx, None);
}

#[test]
fn editor_find_counts_matches_navigates_and_closes_on_escape() {
    let dir = TestDir::new("editor-find");
    let file = dir.path.join("sample.rs");
    std::fs::write(&file, "fn alpha() {}\nlet Beta = 1;\nfn alpha_two() {}\n").unwrap();

    let mut app = test_app(&dir.path);
    app.open_file_in_editor(file, None);
    app.panel_open = true;
    app.panel_tab = PanelTab::Editor;

    let _ = app.update(Message::ToggleEditorFind);
    assert!(app.editor_find_open);

    let _ = app.update(Message::EditorFindQueryChanged("ALPHA".into()));
    assert_eq!(app.editor_find_matches(), vec![1, 3]);
    assert_eq!(app.editor_find_index, 0);

    let _ = app.update(Message::EditorFindNext);
    assert_eq!(app.editor_find_index, 1);

    let _ = app.update(Message::EditorFindNext);
    assert_eq!(app.editor_find_index, 0);

    let _ = app.update(Message::EditorFindPrev);
    assert_eq!(app.editor_find_index, 1);

    let _ = app.update(Message::PopupEscape);
    assert!(!app.editor_find_open);
}

#[test]
fn browser_suggests_html_or_localhost_and_switches_viewport() {
    let dir = TestDir::new("browser-auto");
    let html = dir.path.join("index.html");
    std::fs::write(&html, "<h1>hi</h1>").unwrap();

    let mut app = test_app(&dir.path);
    assert_eq!(
        app.browser_viewport,
        crate::browser::BrowserViewport::Desktop
    );
    let _ = app.update(Message::SetBrowserViewport(
        crate::browser::BrowserViewport::Mobile,
    ));
    assert_eq!(
        app.browser_viewport,
        crate::browser::BrowserViewport::Mobile
    );

    // Localhost detected from terminal buffer when no .html tab is active
    let key = app.active_pty_key();
    app.pty_buffers
        .entry(key)
        .or_default()
        .feed(b"Server ready at http://localhost:5173/demo\r\n");
    let _ = app.update(Message::SelectTab(PanelTab::Browser));
    assert_eq!(app.browser_url, "http://localhost:5173/demo");

    // Reset to default and open .html -> prefers file URI of active HTML tab
    app.browser_url = "https://antigravity.google".into();
    app.open_file_in_editor(html.clone(), None);
    let _ = app.update(Message::SelectTab(PanelTab::Browser));
    assert_eq!(app.browser_url, path_to_file_uri(&html));
}

#[test]
fn context_menu_toggle_escape_and_overlay_exclusivity() {
    let dir = TestDir::new("ctx-menu-toggle");
    let mut app = test_app(&dir.path);

    let _ = app.update(Message::ToggleContextMenu);
    assert!(app.context_menu_open);

    let _ = app.update(Message::ToggleModelPicker);
    assert!(!app.context_menu_open);
    assert!(app.model_picker_open);

    let _ = app.update(Message::ToggleContextMenu);
    assert!(app.context_menu_open);
    assert!(!app.model_picker_open);

    let _ = app.update(Message::PopupEscape);
    assert!(!app.context_menu_open);
}

#[test]
fn context_menu_triggers_mentions_and_actions_safely() {
    let dir = TestDir::new("ctx-menu-triggers");
    let mut app = test_app(&dir.path);

    app.context_menu_open = true;
    let _ = app.update(Message::TriggerComposerMentions);
    assert!(!app.context_menu_open);
    assert_eq!(app.composer_input, "@");
    assert!(app.mention_menu_open);
    let labels: Vec<&str> = app.mention_results.iter().map(|i| i.label.as_str()).collect();
    assert!(labels.contains(&"@diff"));
    assert!(labels.contains(&"@erros"));

    app.composer_input.clear();
    app.context_menu_open = true;
    let _ = app.update(Message::TriggerComposerActions);
    assert!(!app.context_menu_open);
    assert_eq!(app.composer_input, "/");
    assert!(app.slash_menu_open);

    app.composer_input = "analise isso".into();
    app.context_menu_open = true;
    let _ = app.update(Message::TriggerComposerActions);
    assert!(!app.context_menu_open);
    assert_eq!(app.composer_input, "analise isso");
    assert!(app.slash_menu_open);
    assert_eq!(app.slash_results.len(), SLASH_COMMANDS.len());
}

#[test]
fn context_menu_browser_opens_tab_or_attaches_preview() {
    let dir = TestDir::new("ctx-menu-browser");
    let mut app = test_app(&dir.path);
    app.page = Page::Settings;
    app.panel_open = false;
    app.panel_tab = PanelTab::Files;
    app.context_menu_open = true;

    let _ = app.update(Message::ContextActionBrowser);
    assert!(!app.context_menu_open);
    assert_eq!(app.page, Page::Conversation);
    assert!(app.panel_open);
    assert_eq!(app.panel_tab, PanelTab::Browser);
    assert!(app.composer_notice.is_some());
    assert!(app.composer_images.is_empty());

    app.browser_preview_png = Some(vec![137, 80, 78, 71, 13, 10, 26, 10]);
    app.browser_preview_url = Some("http://localhost:3000/app".into());
    app.context_menu_open = true;
    let _ = app.update(Message::ContextActionBrowser);
    assert!(!app.context_menu_open);
    assert_eq!(app.composer_images.len(), 1);
    assert_eq!(app.composer_images[0].mime_type, "image/png");
}

#[test]
fn attach_file_or_image_and_folder_context_resolution() {
    let dir = TestDir::new("ctx-attach-folder");
    let mut app = test_app(&dir.path);
    let root = app.active_cwd();
    let src_dir = root.join("src");
    let sub_dir = src_dir.join("sub");
    let target_dir = root.join("target");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&target_dir).unwrap();
    std::fs::create_dir_all(src_dir.join("target")).unwrap();
    std::fs::write(src_dir.join("main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(sub_dir.join("lib.rs"), "pub fn ok() {}\n").unwrap();
    std::fs::write(src_dir.join("target").join("ignored.rs"), "// skip\n").unwrap();
    let img_path = root.join("shot.png");
    std::fs::write(&img_path, vec![137, 80, 78, 71, 13, 10, 26, 10]).unwrap();

    app.attach_file_or_image_path(img_path);
    assert_eq!(app.composer_images.len(), 1);
    assert_eq!(app.composer_images[0].mime_type, "image/png");
    assert!(app.composer_mentions.is_empty());

    app.attach_file_or_image_path(src_dir.join("main.rs"));
    assert!(app.composer_input.contains("@src/main.rs "));
    assert_eq!(app.composer_mentions.len(), 1);
    assert!(matches!(app.composer_mentions[0], MentionTarget::File(_, _)));

    app.attach_folder_path(src_dir.clone());
    assert!(app.composer_input.contains("@src/ "));
    assert_eq!(app.composer_mentions.len(), 2);
    assert_eq!(app.composer_mentions[1].chip_label(), "@src/");

    let cid = app.active_conversation_id;
    let resources = app.resolve_mentions_to_resources_for_conv(
        cid,
        &app.composer_input,
        &app.composer_mentions,
    );
    let dir_res = resources
        .iter()
        .find(|r| r.rel_path == "src/")
        .expect("recurso de pasta esperado");
    assert!(dir_res.text.contains("main.rs"));
    assert!(dir_res.text.contains("sub/"));
    assert!(!dir_res.text.contains("ignored.rs"));
}

#[test]
fn official_antigravity_slash_commands_filter_and_dispatch() {
    let dir = TestDir::new("official-slash-cmds");
    let mut app = test_app(&dir.path);
    app.agy_available = true;
    app.page = Page::Conversation;

    // 1. All 7 requested official commands are registered and /clear stays at index 0
    assert_eq!(SLASH_COMMANDS[0].command, "/clear");
    for expected in [
        "/compact",
        "/goal",
        "/grill-me",
        "/browser",
        "/swarm",
        "/teamwork",
        "/skills",
    ] {
        assert!(
            SLASH_COMMANDS.iter().any(|c| c.command == expected),
            "comando oficial ausente: {}",
            expected
        );
    }

    // 2. Prefix filtering finds /swarm and selection inserts "/swarm "
    let _ = app.update(Message::ComposerChanged("/sw".into()));
    assert!(app.slash_menu_open);
    assert_eq!(app.slash_results.len(), 1);
    assert_eq!(app.slash_results[0].command, "/swarm");
    let _ = app.update(Message::SelectSlashItem(0));
    assert!(!app.slash_menu_open);
    assert_eq!(app.composer_input, "/swarm ");

    // 3. Selecting a non-immediate command preserves existing draft typed before + -> Ações
    app.composer_input = "investigar bug".into();
    let _ = app.update(Message::TriggerComposerActions);
    assert!(app.slash_menu_open);
    let swarm_idx = app
        .slash_results
        .iter()
        .position(|c| c.command == "/swarm")
        .expect("/swarm presente na lista");
    let _ = app.update(Message::SelectSlashItem(swarm_idx));
    assert_eq!(app.composer_input, "/swarm investigar bug");

    // 4. Selecting /grill-me from prefix inserts "/grill-me "
    let _ = app.update(Message::ComposerChanged("/gr".into()));
    assert_eq!(app.slash_results.len(), 1);
    assert_eq!(app.slash_results[0].command, "/grill-me");
    let _ = app.update(Message::SelectSlashItem(0));
    assert_eq!(app.composer_input, "/grill-me ");

    // 5. Selecting /skills switches to Page::Customizations immediately
    let _ = app.update(Message::ComposerChanged("/sk".into()));
    assert_eq!(app.slash_results.len(), 1);
    assert_eq!(app.slash_results[0].command, "/skills");
    let _ = app.update(Message::SelectSlashItem(0));
    assert_eq!(app.page, Page::Customizations);
    assert!(app.composer_input.is_empty());

    // 6. /plan alone changes mode to Plan without appending a user message
    app.mode = Mode::Auto;
    let initial_msgs = app.active_conversation().unwrap().messages.len();
    app.composer_input = "/plan".into();
    let _ = app.update(Message::SendPrompt);
    assert_eq!(app.mode, Mode::Plan);
    assert_eq!(
        app.active_conversation().unwrap().messages.len(),
        initial_msgs
    );

    // 7. /plan <tarefa> changes mode to Plan AND dispatches the prompt
    app.mode = Mode::Auto;
    app.composer_input = "/plan estruturar arquitetura".into();
    let _ = app.update(Message::SendPrompt);
    assert_eq!(app.mode, Mode::Plan);
    let msgs = &app.active_conversation().unwrap().messages;
    assert!(msgs.len() > initial_msgs);
    assert!(msgs
        .iter()
        .any(|m| m.role == Role::User && m.text == "/plan estruturar arquitetura"));

    // 8. /compact executes immediately when selected from the menu and dispatches "/compact"
    let cid = app.active_conversation_id;
    if let Some(rt) = app.runtimes.get_mut(&cid) {
        rt.running = false;
        rt.active_agent_msg_id = None;
    }
    let _ = app.update(Message::ComposerChanged("/comp".into()));
    assert_eq!(app.slash_results.len(), 1);
    assert_eq!(app.slash_results[0].command, "/compact");
    let _ = app.update(Message::SelectSlashItem(0));
    assert!(app.composer_input.is_empty());
    let msgs_after = &app.active_conversation().unwrap().messages;
    assert!(msgs_after
        .iter()
        .any(|m| m.role == Role::User && m.text == "/compact"));
}

#[test]
fn ask_question_bar_survives_turn_finished_and_submits_answers() {
    let td = TestDir::new("ask_q_submit");
    let mut app = test_app(&td.path);
    app.agy_available = true;
    let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);

    let cid = app.active_conversation_id;
    let sid = "sid-ask-q".to_string();
    if let Some(conv) = app.conversations.iter_mut().find(|c| c.id == cid) {
        conv.agy_conversation_id = Some(sid.clone());
    }

    // Start a turn
    app.composer_input = "faça uma calculadora".into();
    let _ = app.update(Message::SendPrompt);
    while acp_rx.try_recv().is_ok() {}

    let questions = vec![
        crate::acp::AgentQuestion {
            question: "Qual formato?".into(),
            options: vec!["(Recommended) Web".into(), "Python".into()],
            is_multi_select: false,
        },
        crate::acp::AgentQuestion {
            question: "Qual nível?".into(),
            options: vec!["Científica".into(), "Básica".into()],
            is_multi_select: false,
        },
    ];

    // Structured ask_question event arrives
    let _ = app.update(Message::Acp(AcpEvent::AskQuestions {
        session_id: sid.clone(),
        tool_call_id: "call_1".into(),
        questions: questions.clone(),
    }));
    // Select option 0 on Q1 -> auto-advances to Q2
    let _ = app.update(Message::QuestionSelectOption(0, 0));
    {
        let pq = app.runtimes[&cid].pending_questions.as_ref().unwrap();
        assert_eq!(pq.selected[0], vec![0]);
        assert_eq!(pq.active_index, 1);
    }

    // Duplicate tool_call_update with same tool_call_id preserves selection
    let _ = app.update(Message::Acp(AcpEvent::AskQuestions {
        session_id: sid.clone(),
        tool_call_id: "call_1".into(),
        questions,
    }));
    assert_eq!(
        app.runtimes[&cid]
            .pending_questions
            .as_ref()
            .unwrap()
            .selected[0],
        vec![0]
    );

    // Fallback text delta + TurnFinished ("end_turn") must preserve pending_questions
    let _ = app.update(Message::Acp(AcpEvent::TextDelta {
        session_id: sid.clone(),
        text: "Qual formato?\n- [1] (Recommended) Web\n- [2] Python\n".into(),
    }));
    let _ = app.update(Message::Acp(AcpEvent::TurnFinished {
        session_id: sid.clone(),
        stop_reason: "end_turn".into(),
        total_tokens: Some(123),
        error: None,
    }));
    assert!(!app.runtimes[&cid].running);
    assert!(app.runtimes[&cid].pending_questions.is_some());

    // Type custom "Outro..." on Q2 and submit
    let _ = app.update(Message::QuestionOtherChanged(1, "Modo programador".into()));
    let _ = app.update(Message::SubmitQuestions);
    assert!(app.runtimes[&cid].pending_questions.is_none());

    let mut sent_prompt = None;
    while let Ok(cmd) = acp_rx.try_recv() {
        if let AcpCommand::SendPrompt { payload, .. } = cmd {
            sent_prompt = Some(payload.text);
        }
    }
    assert_eq!(
        sent_prompt.as_deref(),
        Some("1. Qual formato?\nResposta: Web\n\n2. Qual nível?\nResposta: Modo programador")
    );
}

#[test]
fn ask_question_bar_pauses_queue_and_clears_on_manual_prompt_or_escape() {
    let td = TestDir::new("ask_q_queue_esc");
    let mut app = test_app(&td.path);
    app.agy_available = true;
    let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);

    let cid = app.active_conversation_id;
    let sid = "sid-ask-queue".to_string();
    if let Some(conv) = app.conversations.iter_mut().find(|c| c.id == cid) {
        conv.agy_conversation_id = Some(sid.clone());
    }

    app.composer_input = "iniciar".into();
    let _ = app.update(Message::SendPrompt);
    // Queue a follow-up prompt while running
    app.runtimes
        .entry(cid)
        .or_default()
        .queued_prompts
        .push_back("próximo passo".into());
    while acp_rx.try_recv().is_ok() {}

    // Ask question arrives and turn finishes
    let _ = app.update(Message::Acp(AcpEvent::AskQuestions {
        session_id: sid.clone(),
        tool_call_id: "call_q".into(),
        questions: vec![crate::acp::AgentQuestion {
            question: "Confirmar?".into(),
            options: vec!["Sim".into(), "Não".into()],
            is_multi_select: false,
        }],
    }));
    let _ = app.update(Message::Acp(AcpEvent::TurnFinished {
        session_id: sid,
        stop_reason: "end_turn".into(),
        total_tokens: None,
        error: None,
    }));

    // Queue MUST stay paused while pending_questions is active
    assert_eq!(app.runtimes[&cid].queued_prompts.len(), 1);
    assert!(app.runtimes[&cid].pending_questions.is_some());

    // Escape dismisses the bar
    let _ = app.update(Message::PopupEscape);
    assert!(app.runtimes[&cid].pending_questions.is_none());

    // Manual prompt also clears an open question bar
    app.runtimes.entry(cid).or_default().pending_questions =
        Some(crate::acp::PendingQuestions::new(
            "call_q2".into(),
            "sid-ask-queue".into(),
            None,
            vec![crate::acp::AgentQuestion {
                question: "Outra?".into(),
                options: vec!["A".into(), "B".into()],
                is_multi_select: false,
            }],
        ));
    app.composer_input = "quero digitar direto".into();
    let _ = app.update(Message::SendPrompt);
    assert!(app.runtimes[&cid].pending_questions.is_none());
}

#[test]
fn ask_question_bar_restores_from_saved_fallback_message() {
    let td = TestDir::new("ask_q_restore");
    let mut app = test_app(&td.path);

    let new_cid = 999;
    let now = Local::now();
    app.conversations.push(Conversation {
        id: new_cid,
        project_id: app.active_project_id,
        agy_conversation_id: Some("sid-saved".into()),
        worktree_path: None,
        worktree_branch: None,
        title: "Calculadora".into(),
        created: now,
        updated_at: Some(now.timestamp()),
        pinned: false,
        messages: vec![ChatMessage {
            id: 500,
            role: Role::Agent,
            mode: Mode::Auto,
            text: "\nQual formato/tecnologia você prefere?\n\
- [1] (Recommended) App Web standalone\n\
- [2] CLI em Python\n\n\
Qual nível de funcionalidades?\n\
- [1] (Recommended) Científica\n\
- [2] Básica\n"
                .into(),
            attachments: Vec::new(),
            work: None,
            artifact_id: None,
            created: now,
            streaming: false,
        }],
        artifacts: Vec::new(),
        active_artifact: None,
    });

    let _ = app.update(Message::SelectConversation(new_cid));
    let pq = app.runtimes[&new_cid]
        .pending_questions
        .as_ref()
        .expect("should restore fallback questions");
    assert_eq!(pq.questions.len(), 2);
    assert_eq!(pq.source_msg_id, Some(500));

    // Dismissing records dismissed_question_msg_id so switching away and back won't reopen
    let _ = app.update(Message::DismissQuestions);
    assert!(app.runtimes[&new_cid].pending_questions.is_none());
    let first_cid = app.conversations[0].id;
    let _ = app.update(Message::SelectConversation(first_cid));
    let _ = app.update(Message::SelectConversation(new_cid));
    assert!(app.runtimes[&new_cid].pending_questions.is_none());
}

fn dummy_attached_image(id: usize, name: &str) -> AttachedImage {
    AttachedImage {
        id,
        name: name.into(),
        mime_type: "image/png".into(),
        bytes: vec![0x89, 0x50, 0x4e, 0x47],
        handle: Handle::from_rgba(1, 1, vec![255, 0, 0, 255]),
    }
}

fn send_control_rpc(
    app: &mut TucanoApp,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let req = crate::control::ControlRequest {
        method: method.into(),
        params,
        reply_tx: tx,
    };
    let _ = app.update(Message::Control(crate::control::ControlEvent::Request(
        std::sync::Arc::new(std::sync::Mutex::new(Some(req))),
    )));
    rx.try_recv().expect("control reply")
}

#[test]
fn dispatch_prompt_multibyte_utf8_and_emoji_do_not_panic() {
    let td = TestDir::new("utf8_prompts");
    let mut app = test_app(&td.path);
    app.agy_available = false;

    let cid = app.active_conversation_id;
    for prompt in ["çãé", "ééé", "🚀abc", "/plán", "/plan revisar çãé 🚀"] {
        let _ = app.dispatch_prompt_for_conv(cid, prompt.into(), Vec::new(), Vec::new());
    }

    let conv = app.active_conversation().expect("active conv");
    assert!(conv.messages.iter().any(|m| m.text == "çãé"));
    assert!(conv.messages.iter().any(|m| m.text == "ééé"));
    assert!(conv.messages.iter().any(|m| m.text == "🚀abc"));
    assert!(conv.messages.iter().any(|m| m.text == "/plan revisar çãé 🚀"));
    assert_eq!(app.mode, Mode::Plan);
}

#[test]
fn trigger_scheduled_task_preserves_composer_and_applies_task_mode() {
    let td = TestDir::new("cron_preserves_composer");
    let mut app = test_app(&td.path);
    let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);
    app.acp_connected = true;
    app.mode = Mode::Auto;

    app.composer_input = "rascunho importante".into();
    app.composer_images = vec![dummy_attached_image(42, "print.png")];
    app.composer_mentions = vec![MentionTarget::GitDiff];

    app.scheduled_tasks.push(ScheduledTask {
        id: 77,
        name: "Revisão diária".into(),
        project_id: 1,
        prompt: "Revise os commits".into(),
        cron_expr: "0 9 * * *".into(),
        mode: "plan".into(),
        enabled: true,
        last_run: None,
        last_status: None,
        last_conversation_id: None,
        last_triggered_minute: None,
    });

    // When agy is unavailable, status must NOT be "Disparado" and composer stays intact
    app.agy_available = false;
    let _ = app.trigger_scheduled_task(77, Local::now());
    assert_ne!(
        app.scheduled_tasks[0].last_status.as_deref(),
        Some("Disparado")
    );
    assert_eq!(app.composer_input, "rascunho importante");
    assert_eq!(app.composer_images.len(), 1);
    assert_eq!(app.composer_mentions.len(), 1);
    assert_eq!(app.mode, Mode::Auto);

    // When agy is available, dispatch starts with task.mode while preserving global state
    app.agy_available = true;
    let _ = app.trigger_scheduled_task(77, Local::now());
    assert_eq!(
        app.scheduled_tasks[0].last_status.as_deref(),
        Some("Disparado")
    );
    assert_eq!(app.composer_input, "rascunho importante");
    assert_eq!(app.composer_images.len(), 1);
    assert_eq!(app.composer_images[0].name, "print.png");
    assert_eq!(app.composer_mentions.len(), 1);
    assert_eq!(app.mode, Mode::Auto);

    let conv = app.active_conversation().expect("cron conv");
    assert_eq!(conv.messages[0].mode, Mode::Plan);
    assert_eq!(conv.messages[0].text, "Revise os commits");

    let mut saw_plan_session = false;
    while let Ok(cmd) = acp_rx.try_recv() {
        if let AcpCommand::EnsureSession { mode, .. } = cmd {
            assert_eq!(mode, Mode::Plan);
            saw_plan_session = true;
        }
    }
    assert!(saw_plan_session, "EnsureSession should receive task mode");

    let reloaded = load_state_from(&app.state_path).expect("state persisted once");
    assert_eq!(reloaded.mode, "auto");
    assert_eq!(
        reloaded.scheduled_tasks[0].last_status.as_deref(),
        Some("Disparado")
    );
}

#[test]
fn control_send_prompt_preserves_composer_draft_and_attachments() {
    let td = TestDir::new("control_send_preserves");
    let mut app = test_app(&td.path);
    let (acp_tx, _acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);
    app.acp_connected = true;
    app.agy_available = true;

    app.composer_input = "meu rascunho local".into();
    app.composer_images = vec![dummy_attached_image(99, "anexo.png")];
    app.composer_mentions = vec![MentionTarget::LspErrors];

    let resp = send_control_rpc(
        &mut app,
        "send_prompt",
        serde_json::json!({ "prompt": "prompt remoto" }),
    )
    .expect("send_prompt ok");
    assert_eq!(resp["sent"], serde_json::Value::Bool(true));

    assert_eq!(app.composer_input, "meu rascunho local");
    assert_eq!(app.composer_images.len(), 1);
    assert_eq!(app.composer_images[0].name, "anexo.png");
    assert_eq!(app.composer_mentions.len(), 1);

    let conv = app.active_conversation().expect("active conv");
    assert!(conv.messages.iter().any(|m| m.text == "prompt remoto"));
    assert!(conv.messages[0].attachments.is_empty());
}

#[test]
fn control_open_file_rejects_outside_workspace_and_allows_inside() {
    let td = TestDir::new("control_open_file_bounds");
    let mut app = test_app(&td.path);
    let proj_dir = app.projects[0].path.clone();

    let inside = proj_dir.join("inside.rs");
    std::fs::write(&inside, "fn main() {}\n").expect("write inside");
    let outside = td.path.join("outside.txt");
    std::fs::write(&outside, "secret").expect("write outside");

    let err = send_control_rpc(
        &mut app,
        "open_file",
        serde_json::json!({ "path": outside.to_string_lossy() }),
    )
    .expect_err("outside absolute path must be rejected");
    assert!(
        err.to_lowercase().contains("fora dos workspaces"),
        "unexpected error: {err}"
    );
    assert!(app.editor_tabs.is_empty());

    let traversal_err = send_control_rpc(
        &mut app,
        "open_file",
        serde_json::json!({ "path": "../outside.txt" }),
    )
    .expect_err("relative traversal must be rejected");
    assert!(
        traversal_err.to_lowercase().contains("fora dos workspaces"),
        "unexpected error: {traversal_err}"
    );
    assert!(app.editor_tabs.is_empty());

    let ok = send_control_rpc(
        &mut app,
        "open_file",
        serde_json::json!({ "path": inside.to_string_lossy() }),
    )
    .expect("inside path must succeed");
    assert!(ok["active_editor_tab"].is_u64());
    assert_eq!(app.editor_tabs.len(), 1);
}

#[test]
fn load_or_backup_state_recovers_from_bak_without_overwriting_it() {
    let td = TestDir::new("state_bak_recovery");
    let state_path = td.path.join("state.json");
    let bak_path = td.path.join("state.json.bak");
    let corrupt_path = td.path.join("state.json.corrupt");

    let mut app = test_app(&td.path);
    app.persist_state();
    let valid_json = std::fs::read_to_string(&state_path).expect("read valid json");
    std::fs::write(&bak_path, &valid_json).expect("write bak");
    std::fs::write(&state_path, "{corrupt json").expect("write corrupt");

    let recovered = load_or_backup_state(&state_path).expect("must recover from .bak");
    assert_eq!(recovered.projects.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&bak_path).expect("read bak"),
        valid_json
    );
    assert_eq!(
        std::fs::read_to_string(&corrupt_path).expect("read corrupt"),
        "{corrupt json"
    );
}

#[test]
fn control_open_project_persists_new_project() {
    let td = TestDir::new("control_open_project_persist");
    let mut app = test_app(&td.path);
    let second_proj = td.path.join("proj2");
    std::fs::create_dir_all(&second_proj).expect("create proj2");

    let resp = send_control_rpc(
        &mut app,
        "open_project",
        serde_json::json!({ "path": second_proj.to_string_lossy() }),
    )
    .expect("open_project ok");
    assert_eq!(resp["created"], serde_json::Value::Bool(true));

    let reloaded = load_state_from(&app.state_path).expect("reloaded state");
    assert!(reloaded
        .projects
        .iter()
        .any(|p| p.path == second_proj));
}

#[test]
fn orphan_permission_and_ask_questions_are_discarded() {
    let td = TestDir::new("orphan_acp_events");
    let mut app = test_app(&td.path);
    app.mode = Mode::Auto;
    let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);
    app.conversations[0].agy_conversation_id = Some("sid-active".into());

    // Orphan PermissionRequest (even with Auto mode) must NOT auto-allow or attach to active conv
    let _ = app.update(Message::Acp(AcpEvent::PermissionRequest {
        worker_key: MAIN_WORKER.into(),
        request: PendingPermission {
            rpc_id: 99,
            session_id: "sid-closed".into(),
            title: "Executar comando?".into(),
            is_question: false,
            warning: None,
            options: vec![PermissionOption {
                option_id: "allow".into(),
                name: "Permitir".into(),
                kind: "allow".into(),
                warning: None,
            }],
        },
    }));
    assert!(app.active_runtime().and_then(|r| r.pending_permission.as_ref()).is_none());
    assert!(acp_rx.try_recv().is_err());
    assert_eq!(
        app.composer_notice.as_deref(),
        Some("Evento órfão ignorado (sessão encerrada).")
    );

    app.composer_notice = None;
    let _ = app.update(Message::Acp(AcpEvent::AskQuestions {
        session_id: "sid-closed".into(),
        tool_call_id: "tc-orphan".into(),
        questions: vec![crate::acp::AgentQuestion {
            question: "Qual opção?".into(),
            options: vec!["A".into(), "B".into()],
            is_multi_select: false,
        }],
    }));
    assert!(app.active_runtime().and_then(|r| r.pending_questions.as_ref()).is_none());
    assert_eq!(
        app.composer_notice.as_deref(),
        Some("Evento órfão ignorado (sessão encerrada).")
    );
}

#[test]
fn abort_inflight_turns_clears_queued_prompts_and_connected_scopes_caps() {
    let td = TestDir::new("abort_clears_queue_caps");
    let mut app = test_app(&td.path);
    app.acp_supports_image = true;
    app.acp_supports_embedded_context = true;
    app.acp_mcp_capabilities = McpCapabilities {
        http: true,
        sse: true,
    };

    // Non-main worker Connected must NOT overwrite global capabilities
    let _ = app.update(Message::Acp(AcpEvent::Connected {
        worker_key: worktree_worker_key(99),
        supports_image: false,
        supports_embedded_context: false,
        mcp_capabilities: McpCapabilities::default(),
    }));
    assert!(app.acp_supports_image);
    assert!(app.acp_supports_embedded_context);
    assert!(app.acp_mcp_capabilities.http);
    assert!(app.acp_mcp_capabilities.sse);

    // Queue prompts on MAIN_WORKER conversation and abort
    let rt = app.runtimes.entry(1).or_default();
    rt.running = true;
    rt.queued_prompts.push_back("primeiro".into());
    rt.queued_prompts.push_back("segundo".into());
    app.cancel_deadlines.insert(1, Instant::now() + Duration::from_secs(5));

    app.abort_inflight_turns_for_worker(MAIN_WORKER, "abortado");
    let rt = app.runtimes.get(&1).expect("runtime exists");
    assert!(!rt.running);
    assert!(rt.queued_prompts.is_empty());
    assert!(!app.cancel_deadlines.contains_key(&1));
}

#[test]
fn background_turn_finished_ignores_local_ui_slash_commands() {
    let td = TestDir::new("bg_turn_ui_slash");
    let mut app = test_app(&td.path);
    let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);
    app.acp_connected = true;
    app.agy_available = true;
    app.page = Page::Conversation;
    app.panel_tab = PanelTab::Files;
    app.mode = Mode::Auto;

    app.conversations[0].agy_conversation_id = Some("sid-bg".into());
    app.conversations.push(Conversation {
        id: 2,
        project_id: 1,
        agy_conversation_id: Some("sid-fg".into()),
        worktree_path: None,
        worktree_branch: None,
        title: "Ativa".into(),
        created: Local::now(),
        updated_at: None,
        pinned: false,
        messages: Vec::new(),
        artifacts: Vec::new(),
        active_artifact: None,
    });
    app.active_conversation_id = 2;
    let rt = app.runtimes.entry(1).or_default();
    rt.running = true;
    rt.queued_prompts.push_back("/review".into());
    rt.queued_prompts.push_back("/skills".into());
    rt.queued_prompts.push_back("/plan".into());
    rt.queued_prompts.push_back("continuar tarefa".into());

    let _ = app.update(Message::Acp(AcpEvent::TurnFinished {
        session_id: "sid-bg".into(),
        stop_reason: "end_turn".into(),
        total_tokens: None,
        error: None,
    }));

    assert_eq!(app.page, Page::Conversation);
    assert_eq!(app.panel_tab, PanelTab::Files);
    assert_eq!(app.mode, Mode::Auto);
    assert!(app.runtimes[&1].queued_prompts.is_empty());
    let mut sent_text = None;
    while let Ok(cmd) = acp_rx.try_recv() {
        if let AcpCommand::SendPrompt { payload, .. } = cmd {
            sent_text = Some(payload.text);
        }
    }
    assert_eq!(sent_text.as_deref(), Some("continuar tarefa"));
}

#[test]
fn teardown_workspace_resources_closes_all_wt_tabs_worker_and_lsp() {
    let td = TestDir::new("teardown_wt_resources");
    let mut app = test_app(&td.path);
    let (pty_tx, mut pty_rx) = mpsc::unbounded_channel();
    let (acp_tx, mut acp_rx) = mpsc::unbounded_channel();
    app.pty_tx = Some(pty_tx);
    app.acp_tx = Some(acp_tx);

    let wt_dir = td.path.join("wt-feat");
    let other_dir = td.path.join("wt-feat2");
    std::fs::create_dir_all(&wt_dir).expect("create wt_dir");
    std::fs::create_dir_all(&other_dir).expect("create other_dir");

    app.conversations[0].worktree_path = Some(wt_dir.clone());
    app.conversations[0].worktree_branch = Some("tucano/feat".into());

    let key1 = wt_dir.to_string_lossy().into_owned();
    let key2 = format!("{}#2", key1);
    let other_key = other_dir.to_string_lossy().into_owned();

    app.terminal_tabs = vec![
        TerminalTab {
            id: 1,
            title: "Terminal 1".into(),
            cwd: wt_dir.clone(),
            pty_key: key1.clone(),
        },
        TerminalTab {
            id: 2,
            title: "Terminal 2".into(),
            cwd: wt_dir.clone(),
            pty_key: key2.clone(),
        },
        TerminalTab {
            id: 3,
            title: "Outro".into(),
            cwd: other_dir.clone(),
            pty_key: other_key.clone(),
        },
    ];
    app.active_terminal_tab.insert(wt_dir.clone(), 2);
    app.active_terminal_tab.insert(other_dir.clone(), 3);
    for k in [&key1, &key2, &other_key] {
        app.pty_spawned.insert(k.clone());
        app.pty_buffers.insert(k.clone(), TerminalBuffer::default());
        app.pty_active_gen.insert(k.clone(), 1);
    }

    let wt_file = wt_dir.join("src").join("lib.rs");
    let other_file = other_dir.join("src").join("main.rs");
    app.lsp_statuses.insert((LspKind::RustAnalyzer, wt_dir.clone()), LspStatus::Ready);
    app.lsp_statuses.insert((LspKind::RustAnalyzer, other_dir.clone()), LspStatus::Ready);
    app.lsp_diagnostics.insert(
        wt_file,
        vec![LspDiagnostic {
            severity: DiagSeverity::Error,
            line: 1,
            col: 1,
            message: "wt err".into(),
            source: None,
        }],
    );
    app.lsp_diagnostics.insert(
        other_file.clone(),
        vec![LspDiagnostic {
            severity: DiagSeverity::Warning,
            line: 2,
            col: 1,
            message: "other warn".into(),
            source: None,
        }],
    );

    app.teardown_workspace_resources(&wt_dir);

    assert_eq!(app.terminal_tabs.len(), 1);
    assert_eq!(app.terminal_tabs[0].pty_key, other_key);
    assert!(!app.active_terminal_tab.contains_key(&wt_dir));
    assert!(app.active_terminal_tab.contains_key(&other_dir));
    assert!(!app.pty_spawned.contains(&key1));
    assert!(!app.pty_spawned.contains(&key2));
    assert!(app.pty_spawned.contains(&other_key));
    assert!(!app.pty_buffers.contains_key(&key1));
    assert!(!app.pty_buffers.contains_key(&key2));
    assert!(!app.pty_active_gen.contains_key(&key1));
    assert!(!app.pty_active_gen.contains_key(&key2));
    assert!(!app.lsp_statuses.contains_key(&(LspKind::RustAnalyzer, wt_dir.clone())));
    assert!(app.lsp_statuses.contains_key(&(LspKind::RustAnalyzer, other_dir)));
    assert_eq!(app.lsp_diagnostics.len(), 1);
    assert!(app.lsp_diagnostics.contains_key(&other_file));

    let mut closed_keys = HashSet::new();
    while let Ok(cmd) = pty_rx.try_recv() {
        if let PtyCommand::Close { key } = cmd {
            closed_keys.insert(key);
        }
    }
    assert!(closed_keys.contains(&key1));
    assert!(closed_keys.contains(&key2));
    assert!(!closed_keys.contains(&other_key));

    let mut closed_worker = None;
    while let Ok(cmd) = acp_rx.try_recv() {
        if let AcpCommand::CloseWorker { worker_key } = cmd {
            closed_worker = Some(worker_key);
        }
    }
    assert_eq!(closed_worker, Some(worktree_worker_key(1)));
}

#[test]
fn new_conversation_resets_current_dir_away_from_worktree() {
    let td = TestDir::new("new_conv_resets_cwd");
    let mut app = test_app(&td.path);
    let proj_dir = app.projects[0].path.clone();
    let wt_dir = td.path.join("wt-old");
    std::fs::create_dir_all(&wt_dir).expect("create wt_dir");
    app.conversations[0].worktree_path = Some(wt_dir.clone());
    app.conversations[0].worktree_branch = Some("tucano/old".into());
    app.current_dir = wt_dir.clone();
    app.expanded_dirs.insert(wt_dir);

    let _ = app.update(Message::NewConversation);

    assert_eq!(app.current_dir, proj_dir);
    assert!(app.expanded_dirs.is_empty());
}

#[test]
fn total_lsp_diagnostics_and_errors_text_filter_to_active_cwd() {
    let td = TestDir::new("lsp_diag_filter");
    let mut app = test_app(&td.path);
    let proj_dir = app.projects[0].path.clone();
    let other_dir = td.path.join("proj2");
    std::fs::create_dir_all(&other_dir).expect("create other_dir");

    app.lsp_diagnostics.insert(
        proj_dir.join("src").join("main.rs"),
        vec![
            LspDiagnostic {
                severity: DiagSeverity::Error,
                line: 10,
                col: 3,
                message: "erro ativo".into(),
                source: None,
            },
            LspDiagnostic {
                severity: DiagSeverity::Warning,
                line: 12,
                col: 1,
                message: "aviso ativo".into(),
                source: None,
            },
        ],
    );
    app.lsp_diagnostics.insert(
        other_dir.join("src").join("other.rs"),
        vec![LspDiagnostic {
            severity: DiagSeverity::Error,
            line: 1,
            col: 1,
            message: "erro externo".into(),
            source: None,
        }],
    );

    assert_eq!(app.total_lsp_diagnostics(), (1, 1));
    let txt = app.build_lsp_errors_text();
    assert!(txt.contains("erro ativo"));
    assert!(txt.contains("aviso ativo"));
    assert!(!txt.contains("erro externo"));
}

#[test]
fn cancel_turn_timeout_releases_stuck_running_state() {
    let td = TestDir::new("cancel_timeout");
    let mut app = test_app(&td.path);
    let (acp_tx, _acp_rx) = mpsc::unbounded_channel();
    app.acp_tx = Some(acp_tx);
    app.acp_connected = true;
    app.conversations[0].agy_conversation_id = Some("sid-stuck".into());
    app.conversations[0].messages.push(ChatMessage {
        id: 77,
        role: Role::Agent,
        mode: Mode::Auto,
        text: String::new(),
        attachments: Vec::new(),
        work: None,
        artifact_id: None,
        created: Local::now(),
        streaming: true,
    });
    app.runtimes.insert(
        1,
        ConvRuntime {
            running: true,
            turn_started: Some(Instant::now()),
            active_agent_msg_id: Some(77),
            ..Default::default()
        },
    );

    let _ = app.update(Message::CancelTurn);
    assert!(app.runtimes[&1].running);
    assert!(app.runtimes[&1].cancel_requested);
    assert!(app.cancel_deadlines.contains_key(&1));

    // Simulate 10s elapsed
    app.cancel_deadlines
        .insert(1, Instant::now() - Duration::from_secs(1));
    let _ = app.update(Message::ActivityPulseTick);

    assert!(!app.runtimes[&1].running);
    assert!(!app.runtimes[&1].cancel_requested);
    assert!(!app.cancel_deadlines.contains_key(&1));
    assert!(!app.conversations[0].messages[0].streaming);
    assert_eq!(
        app.composer_notice.as_deref(),
        Some("Cancelamento expirou; turno liberado localmente.")
    );
}

#[test]
fn editor_find_matches_cached_invalidates_on_query_edit_and_tab_switch() {
    let td = TestDir::new("editor_find_cache");
    let file_a = td.path.join("a.rs");
    let file_b = td.path.join("b.rs");
    std::fs::write(&file_a, "let needle = 1;\nlet other = 2;\nlet needle2 = 3;\n").unwrap();
    std::fs::write(&file_b, "fn ok() {}\nlet needle = 9;\n").unwrap();

    let mut app = test_app(&td.path);
    app.open_file_in_editor(file_a, None);
    let tab_a = app.active_editor_tab.expect("tab_a");
    app.open_file_in_editor(file_b, None);
    let tab_b = app.active_editor_tab.expect("tab_b");

    let _ = app.update(Message::EditorFindQueryChanged("needle".into()));
    assert_eq!(app.editor_find_matches_cached(), &[2]);

    // Switching tab invalidates cache
    let _ = app.update(Message::SelectEditorTab(tab_a));
    assert_eq!(app.editor_find_matches_cached(), &[1, 3]);

    // Editing tab text invalidates cache (insert a line at top via Enter)
    let _ = app.update(Message::EditorAction(
        tab_a,
        text_editor::Action::Move(text_editor::Motion::DocumentStart),
    ));
    let _ = app.update(Message::EditorAction(
        tab_a,
        text_editor::Action::Edit(text_editor::Edit::Enter),
    ));
    assert_eq!(app.editor_find_matches_cached(), &[2, 4]);

    // Closing active tab switches back to tab_b and refreshes cache
    app.editor_tabs[0].dirty = false;
    let _ = app.update(Message::CloseEditorTab(tab_a));
    assert_eq!(app.active_editor_tab, Some(tab_b));
    assert_eq!(app.editor_find_matches_cached(), &[2]);
}

#[test]
fn popup_escape_closes_lsp_popups_before_dismissing_pending_questions() {
    let td = TestDir::new("escape_lsp_before_questions");
    let mut app = test_app(&td.path);
    app.runtimes.insert(
        1,
        ConvRuntime {
            pending_questions: Some(PendingQuestions::new(
                "tc-1".into(),
                "sid-1".into(),
                None,
                vec![crate::acp::AgentQuestion {
                    question: "Confirmar?".into(),
                    options: vec!["Sim".into(), "Não".into()],
                    is_multi_select: false,
                }],
            )),
            ..Default::default()
        },
    );
    app.lsp_rename_open = true;
    app.lsp_hover_text = Some("fn demo()".into());
    app.lsp_completions.push(crate::lsp::LspCompletionItem {
        label: "demo".into(),
        insert_text: "demo()".into(),
        detail: None,
    });

    // First Escape clears LSP popups, keeps pending_questions intact
    let _ = app.update(Message::PopupEscape);
    assert!(!app.lsp_rename_open);
    assert!(app.lsp_hover_text.is_none());
    assert!(app.lsp_completions.is_empty());
    assert!(app.active_runtime().and_then(|r| r.pending_questions.as_ref()).is_some());

    // Second Escape dismisses pending_questions
    let _ = app.update(Message::PopupEscape);
    assert!(app.active_runtime().and_then(|r| r.pending_questions.as_ref()).is_none());
}

#[test]
fn has_any_popup_open_gates_tab_and_arrow_shortcuts() {
    let td = TestDir::new("popup_gates_keys");
    let mut app = test_app(&td.path);

    assert!(!app.has_any_popup_open());
    assert!(handle_shortcut_base(Key::Named(Named::Tab), Modifiers::empty()).is_none());
    assert!(handle_shortcut_base(Key::Named(Named::ArrowUp), Modifiers::empty()).is_none());
    assert!(handle_shortcut_base(Key::Named(Named::ArrowDown), Modifiers::empty()).is_none());
    assert!(matches!(
        handle_shortcut_base(Key::Named(Named::Escape), Modifiers::empty()),
        Some(Message::PopupEscape)
    ));

    // When a popup is open, handle_shortcut captures Tab/Arrows
    app.mention_menu_open = true;
    assert!(app.has_any_popup_open());
    assert!(matches!(
        handle_shortcut(Key::Named(Named::Tab), Modifiers::empty()),
        Some(Message::PopupAccept)
    ));
    assert!(matches!(
        handle_shortcut(Key::Named(Named::ArrowUp), Modifiers::empty()),
        Some(Message::PopupUp)
    ));
    assert!(matches!(
        handle_shortcut(Key::Named(Named::ArrowDown), Modifiers::empty()),
        Some(Message::PopupDown)
    ));

    // Overlay hides mention/slash popup gating
    app.overview_open = true;
    assert!(!app.has_any_popup_open());

    app.overview_open = false;
    app.mention_menu_open = false;
    app.quick_open = true;
    assert!(app.has_any_popup_open());
}

#[test]
fn delete_conversation_removes_jsonl_file() {
    let td = TestDir::new("delete_conv_jsonl");
    let mut app = test_app(&td.path);
    app.conversations.push(Conversation {
        id: 2,
        project_id: 1,
        agy_conversation_id: None,
        worktree_path: None,
        worktree_branch: None,
        title: "Para excluir".into(),
        created: Local::now(),
        updated_at: Some(Local::now().timestamp()),
        pinned: false,
        messages: vec![ChatMessage {
            id: 10,
            role: Role::User,
            mode: Mode::Auto,
            text: "oi".into(),
            attachments: Vec::new(),
            work: None,
            artifact_id: None,
            created: Local::now(),
            streaming: false,
        }],
        artifacts: Vec::new(),
        active_artifact: None,
    });
    app.mark_conv_dirty(2);
    app.persist_state();

    let conv2_jsonl = crate::storage::conversations_dir(&app.state_path).join("2.jsonl");
    assert!(conv2_jsonl.is_file(), "2.jsonl deve existir antes da exclusão");

    let _ = app.update(Message::DeleteConversation(2));
    assert!(!conv2_jsonl.exists(), "2.jsonl deve ser removido ao excluir conversa");
    assert!(app.conversations.iter().all(|c| c.id != 2));
}

#[test]
fn mention_search_loaded_ignores_stale_generation() {
    let td = TestDir::new("mention_async_gen");
    let mut app = test_app(&td.path);
    app.composer_input = "@ma".into();
    app.mention_search_gen = 5;

    // Stale generation (4 != 5) is ignored
    let _ = app.update(Message::MentionSearchLoaded(
        4,
        "ma".into(),
        vec![FileMatch {
            path: app.current_dir.join("stale.rs"),
            rel_path: "stale.rs".into(),
            score: 10,
        }],
    ));
    assert!(app.mention_results.is_empty());

    // Matching generation populates mention results
    let _ = app.update(Message::MentionSearchLoaded(
        5,
        "ma".into(),
        vec![FileMatch {
            path: app.current_dir.join("src/main.rs"),
            rel_path: "src/main.rs".into(),
            score: 100,
        }],
    ));
    assert!(app.mention_menu_open);
    assert!(app.mention_results.iter().any(|m| m.label == "@src/main.rs"));
}

#[test]
fn window_and_panel_resize_send_pty_resize() {
    let td = TestDir::new("pty_resize_wiring");
    let mut app = test_app(&td.path);
    let (pty_tx, mut pty_rx) = mpsc::unbounded_channel();
    app.pty_tx = Some(pty_tx);
    app.panel_open = true;
    app.panel_tab = PanelTab::Terminal;
    let key = app.ensure_default_terminal_tab();
    app.pty_spawned.insert(key.clone());

    let _ = app.update(Message::WindowResized(1400.0, 900.0));
    match pty_rx.try_recv() {
        Ok(PtyCommand::Resize { key: k, cols, rows }) => {
            assert_eq!(k, key);
            assert!(cols >= 40 && rows >= 12);
        }
        other => panic!("esperava PtyCommand::Resize, recebeu {:?}", other),
    }

    app.panel_dragging = true;
    app.panel_drag_start_width = app.panel_width;
    app.panel_width = 720.0;
    let _ = app.update(Message::PanelResizeEnd);
    match pty_rx.try_recv() {
        Ok(PtyCommand::Resize { key: k, cols, .. }) => {
            assert_eq!(k, key);
            assert!(cols > 80);
        }
        other => panic!("esperava PtyCommand::Resize após PanelResizeEnd, recebeu {:?}", other),
    }
}

#[test]
fn triage_prioritizes_permission_then_question_then_running_and_jumps() {
    let td = TestDir::new("triage_priority");
    let mut app = test_app(&td.path);
    let proj_id = app.active_project_id;
    let c1 = app.active_conversation_id;
    let c2 = app.create_new_conversation(proj_id);
    let c3 = app.create_new_conversation(proj_id);

    app.runtimes.entry(c1).or_default().running = true;
    if let Some(conv) = app.conversations.iter_mut().find(|c| c.id == c1) {
        conv.messages.push(ChatMessage {
            id: 501,
            role: Role::Agent,
            mode: Mode::Auto,
            text: String::new(),
            attachments: Vec::new(),
            work: Some(WorkLog {
                seconds: 1.0,
                steps: vec![WorkStep {
                    verb: "Editou".into(),
                    badge: Some("RS".into()),
                    target: "src/ui/sidebar.rs".into(),
                    detail: String::new(),
                }],
                tool_ids: Vec::new(),
                thought: String::new(),
                expanded: false,
                tokens: None,
            }),
            artifact_id: None,
            created: Local::now(),
            streaming: true,
        });
    }

    app.runtimes.entry(c2).or_default().pending_questions = Some(PendingQuestions::new(
        "tc-1".into(),
        "sess-2".into(),
        Some(600),
        vec![crate::acp::AgentQuestion {
            question: "Qual porta usar?".into(),
            options: vec!["(Recommended) 3000".into()],
            is_multi_select: false,
        }],
    ));

    app.runtimes.entry(c3).or_default().pending_permission = Some(crate::acp::PendingPermission {
        rpc_id: 99,
        session_id: "sess-3".into(),
        title: "Rodar cargo test".into(),
        is_question: false,
        warning: None,
        options: Vec::new(),
    });

    let triage = app.triage_items();
    assert_eq!(triage.len(), 3);
    assert_eq!(triage[0].conv_id, c3);
    assert_eq!(triage[0].kind, TriageKind::Permission);
    assert_eq!(triage[1].conv_id, c2);
    assert_eq!(triage[1].kind, TriageKind::Question);
    assert_eq!(triage[2].conv_id, c1);
    assert_eq!(triage[2].kind, TriageKind::Running);
    assert_eq!(
        triage[2].checkpoint.as_deref(),
        Some("Editou src/ui/sidebar.rs")
    );
    assert_eq!(app.attention_count(), 2);

    app.active_conversation_id = c1;
    let _ = app.update(Message::JumpToNextAttention);
    assert_eq!(app.active_conversation_id, c3);
    let _ = app.update(Message::JumpToNextAttention);
    assert_eq!(app.active_conversation_id, c2);
    let _ = app.update(Message::JumpToNextAttention);
    assert_eq!(app.active_conversation_id, c3);
}

#[test]
fn external_worktrees_are_filtered_and_imported_without_duplication() {
    let td = TestDir::new("external_wt_import");
    let mut app = test_app(&td.path);
    let proj_id = app.active_project_id;
    let ext_path = td.path.join("wt-externo");
    std::fs::create_dir_all(&ext_path).expect("create ext wt");
    let wt = ExternalWorktree {
        path: ext_path.clone(),
        branch: Some("feat/orca-triage".into()),
    };

    let _ = app.update(Message::ExternalWorktreesLoaded(proj_id, vec![wt.clone()]));
    assert_eq!(app.untracked_external_worktrees(proj_id).len(), 1);

    let _ = app.update(Message::ImportExternalWorktree(proj_id, wt.clone()));
    assert_eq!(app.untracked_external_worktrees(proj_id).len(), 0);
    let active = app.active_conversation().expect("imported conv");
    assert_eq!(active.worktree_path.as_deref(), Some(ext_path.as_path()));
    assert_eq!(active.worktree_branch.as_deref(), Some("feat/orca-triage"));

    let count_before = app.conversations.len();
    let _ = app.update(Message::ImportExternalWorktree(proj_id, wt));
    assert_eq!(app.conversations.len(), count_before);
}

#[test]
fn keyboard_first_shortcuts_and_cycle_effort_work() {
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    let alt_shift = Modifiers::ALT | Modifiers::SHIFT;

    assert!(matches!(
        handle_shortcut_base(Key::Character("a".into()), ctrl_shift),
        Some(Message::JumpToNextAttention)
    ));
    assert!(matches!(
        handle_shortcut_base(Key::Character("m".into()), alt_shift),
        Some(Message::ToggleMode)
    ));
    assert!(matches!(
        handle_shortcut_base(Key::Character("e".into()), alt_shift),
        Some(Message::CycleEffort)
    ));

    let td = TestDir::new("cycle_effort_and_mode");
    let mut app = test_app(&td.path);
    app.agy_selected_effort = "Low".into();
    let _ = app.update(Message::CycleEffort);
    assert_eq!(app.agy_selected_effort, "Medium");
    let _ = app.update(Message::CycleEffort);
    assert_eq!(app.agy_selected_effort, "High");
}

#[test]
fn fleet_bucket_classification_and_toggle() {
    assert_eq!(
        classify_fleet_bucket(true, false, false, false),
        FleetBucket::Attention
    );
    assert_eq!(
        classify_fleet_bucket(false, true, true, true),
        FleetBucket::Attention
    );
    assert_eq!(
        classify_fleet_bucket(false, false, true, true),
        FleetBucket::Running
    );
    assert_eq!(
        classify_fleet_bucket(false, false, false, true),
        FleetBucket::Review
    );
    assert_eq!(
        classify_fleet_bucket(false, false, false, false),
        FleetBucket::Idle
    );

    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    assert!(matches!(
        handle_shortcut_base(Key::Character("o".into()), ctrl_shift),
        Some(Message::ToggleFleet)
    ));

    let td = TestDir::new("fleet_toggle");
    let mut app = test_app(&td.path);
    assert!(!app.fleet_open);
    let _ = app.update(Message::ToggleFleet);
    assert!(app.fleet_open);
    let target_id = app.conversations[0].id;
    let _ = app.update(Message::OpenFleetCard(target_id));
    assert!(!app.fleet_open);
    assert_eq!(app.page, Page::Conversation);
}

#[test]
fn acp_text_delta_dedup_prevents_replayed_full_response() {
    let mut dst = String::new();
    let sample = "Calculadora criada em [index.html](file:///C:/Users/marlo/Downloads/calculadora/index.html) com histórico e suporte a teclado.";
    crate::state::acp_handlers::append_text_delta_dedup(&mut dst, sample);
    crate::state::acp_handlers::append_text_delta_dedup(&mut dst, sample);
    assert_eq!(dst, sample);

    // Small incremental chunks must never be dropped.
    let mut stream = String::new();
    crate::state::acp_handlers::append_text_delta_dedup(&mut stream, "ha");
    crate::state::acp_handlers::append_text_delta_dedup(&mut stream, "ha");
    assert_eq!(stream, "haha");
}
