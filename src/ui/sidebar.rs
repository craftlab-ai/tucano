use chrono::Local;
use iced::widget::{
    button, column, container, horizontal_space, image, row, scrollable, text, text_input,
};
use iced::{Alignment, Color, Element, Font, Length, Padding};

use crate::model::{format_relative_time, Page};
use crate::state::{
    sidebar_rename_input_id, sidebar_search_input_id, Message, TriageKind, TucanoApp,
};
use crate::theme::{
    bare_input, boxed, chip, fill, icon_btn, row_btn, thin_scroll, Palette, MEDIUM, SEMIBOLD,
};
use crate::ui::icons::{icon, Icon};

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let search_active = app.search_open || !app.search_query.is_empty();
    let top_controls = container(
        row![
            image(app.logo_handle.clone()).width(20).height(20),
            text("Tucano").size(13).font(SEMIBOLD).color(p.text),
            horizontal_space(),
            button(icon(Icon::PanelLeft, 14.0, p.muted))
                .padding([5, 6])
                .style(icon_btn(p))
                .on_press(Message::ToggleSidebar),
            nav_icon(Icon::ArrowLeft, app.can_nav_back(), Message::NavBack, p),
            nav_icon(Icon::ArrowRight, app.can_nav_forward(), Message::NavForward, p),
            button(icon(
                Icon::Search,
                14.0,
                if search_active { p.text } else { p.muted }
            ))
            .padding([5, 6])
            .style(icon_btn(p))
            .on_press(Message::ToggleSearch),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .height(40)
    .padding([0, 10])
    .align_y(Alignment::Center);

    let nav_actions = column![
        sidebar_action(
            Icon::Plus,
            "Nova conversa",
            false,
            Message::NewConversation,
            p
        ),
        sidebar_action(
            Icon::Clock,
            "Automações",
            app.page == Page::Automations,
            Message::SetPage(Page::Automations),
            p,
        ),
        sidebar_action(
            Icon::Sliders,
            "Customizações",
            app.page == Page::Customizations,
            Message::SetPage(Page::Customizations),
            p,
        ),
    ]
    .spacing(2);

    // Compact always-visible conversation filter with clear button when filled.
    let mut filter_row = row![
        icon(
            Icon::Search,
            12.0,
            if !app.search_query.is_empty() {
                p.accent
            } else {
                p.muted
            }
        ),
        text_input("Filtrar conversas...", &app.search_query)
            .id(sidebar_search_input_id())
            .on_input(Message::SearchChanged)
            .padding([2, 2])
            .size(11.5)
            .style(bare_input(p))
            .width(Length::Fill),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    if !app.search_query.is_empty() {
        filter_row = filter_row.push(
            button(icon(Icon::Close, 11.0, p.muted))
                .padding([2, 3])
                .style(icon_btn(p))
                .on_press(Message::ClearSearch),
        );
    }

    let filter_box = container(
        container(filter_row)
            .padding([4, 7])
            .width(Length::Fill)
            .style(boxed(
                p.surface,
                if search_active { p.muted } else { p.border },
                8.0,
            )),
    )
    .padding([2, 8]);

    let body = column![top_controls, nav_actions, filter_box].spacing(6);

    let projects_hdr = container(
        row![
            text("Projetos").size(11.5).font(MEDIUM).color(p.muted),
            horizontal_space(),
            button(icon(Icon::Plus, 13.0, p.muted))
                .padding([4, 5])
                .style(icon_btn(p))
                .on_press(Message::AddProjectDialog),
        ]
        .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: 8.0,
        right: 10.0,
        bottom: 2.0,
        left: 10.0,
    });

    let filtering = !app.search_query.trim().is_empty();
    let now_epoch = Local::now().timestamp();
    let mut tree = column![].spacing(4);
    let mut total_matches = 0usize;

    for proj in &app.projects {
        let convs = app.filtered_conversations_for_project(proj.id);
        if filtering && convs.is_empty() {
            continue;
        }
        total_matches += convs.len();

        let is_proj_active = proj.id == app.active_project_id;
        let show_convs = proj.expanded || filtering;
        let chevron = if show_convs {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };

        let proj_row = row![
            button(
                row![
                    icon(chevron, 12.0, p.muted),
                    icon(
                        Icon::Folder,
                        14.0,
                        if is_proj_active { p.text } else { p.muted }
                    ),
                    text(&proj.name)
                        .size(12.5)
                        .font(MEDIUM)
                        .color(if is_proj_active { p.text } else { p.text_2 }),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(row_btn(p, false))
            .on_press(Message::ToggleProject(proj.id)),
            button(icon(Icon::GitBranch, 12.5, p.muted))
                .padding([5, 5])
                .style(icon_btn(p))
                .on_press(Message::CreateWorktreeConversation(proj.id, None)),
        ]
        .spacing(2)
        .align_y(Alignment::Center);

        tree = tree.push(proj_row);

        if show_convs {
            let external_wts = app.untracked_external_worktrees(proj.id);
            if !external_wts.is_empty() && !filtering {
                let mut ext_col = column![
                    row![
                        icon(Icon::GitBranch, 10.5, p.plan_text),
                        text(format!("Worktrees externos ({})", external_wts.len()))
                            .size(10.5)
                            .font(MEDIUM)
                            .color(p.plan_text),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                ]
                .spacing(4);

                for wt in external_wts.into_iter().take(4) {
                    let wt_label = wt.branch.as_deref().unwrap_or_else(|| {
                        wt.path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("worktree")
                    });
                    ext_col = ext_col.push(
                        row![
                            text(truncate(wt_label, 18))
                                .size(10.5)
                                .color(p.text_2)
                                .wrapping(text::Wrapping::None),
                            horizontal_space(),
                            button(
                                text("Importar")
                                    .size(10.0)
                                    .font(MEDIUM)
                                    .color(p.accent)
                                    .wrapping(text::Wrapping::None),
                            )
                            .padding([1, 6])
                            .style(icon_btn(p))
                            .on_press(Message::ImportExternalWorktree(proj.id, wt.clone())),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    );
                }

                tree = tree.push(
                    container(
                        container(ext_col)
                            .padding([6, 8])
                            .width(Length::Fill)
                            .style(boxed(p.surface, p.border, 8.0)),
                    )
                    .padding(Padding {
                        top: 2.0,
                        right: 0.0,
                        bottom: 2.0,
                        left: 12.0,
                    }),
                );
            }

            for conv in convs {
                let active =
                    app.page == Page::Conversation && conv.id == app.active_conversation_id;
                let is_running = app.is_conv_running(conv.id);
                let has_perm = app
                    .conv_runtime(conv.id)
                    .is_some_and(|r| r.pending_permission.is_some());
                let is_renaming = app.renaming_conversation_id == Some(conv.id);
                let is_confirming_delete = app.confirm_delete_conversation == Some(conv.id);

                if is_renaming {
                    let rename_card = container(
                        column![
                            row![
                                text_input("Novo título...", &app.rename_conversation_input)
                                    .id(sidebar_rename_input_id())
                                    .on_input(Message::RenameConversationInputChanged)
                                    .on_submit(Message::CommitRenameConversation)
                                    .padding([2, 4])
                                    .size(12)
                                    .style(bare_input(p))
                                    .width(Length::Fill),
                                button(icon(Icon::Check, 11.5, p.ok))
                                    .padding([3, 4])
                                    .style(icon_btn(p))
                                    .on_press(Message::CommitRenameConversation),
                                button(icon(Icon::Close, 11.5, p.muted))
                                    .padding([3, 4])
                                    .style(icon_btn(p))
                                    .on_press(Message::CancelRenameConversation),
                            ]
                            .spacing(2)
                            .align_y(Alignment::Center),
                            text("Enter salva · Esc cancela").size(9.5).color(p.muted),
                        ]
                        .spacing(3),
                    )
                    .width(Length::Fill)
                    .padding([5, 7])
                    .style(boxed(p.surface, p.accent, 8.0));

                    tree = tree.push(container(rename_card).padding(Padding {
                        top: 0.0,
                        right: 0.0,
                        bottom: 0.0,
                        left: 12.0,
                    }));
                    continue;
                }

                let rel_time = format_relative_time(conv.effective_updated_at(), now_epoch);
                let title_limit = match (is_running && !has_perm, conv.pinned) {
                    (true, true) => 12,
                    (true, false) => 14,
                    (false, true) => 18,
                    (false, false) => 21,
                };
                let short_title = truncate(&conv.title, title_limit);

                let mut label_row = row![].spacing(5).align_y(Alignment::Center);

                if has_perm {
                    label_row = label_row.push(
                        container(text("!").size(9.5).font(MEDIUM).color(p.on_accent))
                            .padding([0, 4])
                            .style(chip(p.accent, 999.0)),
                    );
                } else if is_running {
                    let pulse_high = app.activity_pulse_phase.is_multiple_of(2);
                    let halo_alpha = if pulse_high { 0.45 } else { 0.16 };
                    let core_color = if pulse_high { p.accent } else { p.accent_hover };
                    let pulse_dot = container(
                        container(text(""))
                            .width(6)
                            .height(6)
                            .style(chip(core_color, 999.0)),
                    )
                    .width(12)
                    .height(12)
                    .center_x(12)
                    .center_y(12)
                    .style(chip(Color { a: halo_alpha, ..p.accent }, 999.0));
                    label_row = label_row.push(pulse_dot);
                }

                if conv.pinned {
                    label_row = label_row.push(icon(Icon::Pin, 10.5, p.accent));
                }

                label_row = label_row
                    .push(
                        text(short_title)
                            .size(12.5)
                            .font(if active { MEDIUM } else { Font::DEFAULT })
                            .color(if active { p.text } else { p.text_2 })
                            .wrapping(text::Wrapping::None),
                    )
                    .push(horizontal_space());

                if is_running && !has_perm {
                    label_row = label_row.push(
                        container(
                            text("ativo")
                                .size(9.5)
                                .font(MEDIUM)
                                .color(p.accent)
                                .wrapping(text::Wrapping::None),
                        )
                        .padding([1, 5])
                        .style(chip(Color { a: 0.16, ..p.accent }, 999.0)),
                    );
                }

                label_row = label_row.push(
                    text(rel_time)
                        .size(10.5)
                        .color(p.muted)
                        .wrapping(text::Wrapping::None),
                );

                let mut conv_col = column![label_row].spacing(2);
                if let Some(br) = &conv.worktree_branch {
                    let short_br = br.strip_prefix("tucano/").unwrap_or(br);
                    conv_col = conv_col.push(
                        row![
                            icon(Icon::GitBranch, 10.0, p.plan_text),
                            text(truncate(short_br, 20))
                                .size(10.0)
                                .color(p.plan_text),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    );
                }

                let main_btn = button(conv_col)
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(row_btn(p, active))
                    .on_press(Message::SelectConversation(conv.id));

                let mut item_col = column![main_btn].spacing(3);

                if is_confirming_delete {
                    let prompt_label = if app.conversations.len() <= 1 {
                        "Limpar?"
                    } else {
                        "Excluir?"
                    };
                    let confirm_bar = container(
                        row![
                            icon(Icon::AlertTriangle, 11.0, p.minus),
                            text(prompt_label)
                                .size(10.5)
                                .font(MEDIUM)
                                .color(p.minus)
                                .wrapping(text::Wrapping::None),
                            horizontal_space(),
                            button(
                                text("Sim")
                                    .size(10.5)
                                    .font(MEDIUM)
                                    .color(p.minus)
                                    .wrapping(text::Wrapping::None),
                            )
                            .padding([2, 6])
                            .style(icon_btn(p))
                            .on_press(Message::DeleteConversation(conv.id)),
                            button(
                                text("Não")
                                    .size(10.5)
                                    .color(p.muted)
                                    .wrapping(text::Wrapping::None),
                            )
                            .padding([2, 6])
                            .style(icon_btn(p))
                            .on_press(Message::CancelDeleteConversation),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 6])
                    .style(boxed(p.minus_bg, p.minus_border, 7.0));
                    item_col = item_col.push(confirm_bar);
                } else if active {
                    let pin_label = if conv.pinned { "Fixada" } else { "Fixar" };
                    let pin_color = if conv.pinned { p.accent } else { p.muted };
                    let actions_bar = container(
                        row![
                            button(
                                row![
                                    icon(Icon::Pin, 10.5, pin_color),
                                    text(pin_label)
                                        .size(10.0)
                                        .color(pin_color)
                                        .wrapping(text::Wrapping::None),
                                ]
                                .spacing(3)
                                .align_y(Alignment::Center),
                            )
                            .padding([3, 5])
                            .style(icon_btn(p))
                            .on_press(Message::TogglePinConversation(conv.id)),
                            button(
                                row![
                                    icon(Icon::Edit, 10.5, p.muted),
                                    text("Renomear")
                                        .size(10.0)
                                        .color(p.muted)
                                        .wrapping(text::Wrapping::None),
                                ]
                                .spacing(3)
                                .align_y(Alignment::Center),
                            )
                            .padding([3, 5])
                            .style(icon_btn(p))
                            .on_press(Message::StartRenameConversation(conv.id)),
                            horizontal_space(),
                            button(icon(Icon::Fork, 11.0, p.muted))
                                .padding([3, 5])
                                .style(icon_btn(p))
                                .on_press(Message::ForkConversation),
                            button(icon(Icon::Trash, 11.0, p.muted))
                                .padding([3, 5])
                                .style(icon_btn(p))
                                .on_press(Message::RequestDeleteConversation(conv.id)),
                        ]
                        .spacing(2)
                        .align_y(Alignment::Center),
                    )
                    .padding([0, 4]);
                    item_col = item_col.push(actions_bar);
                }

                tree = tree.push(container(item_col).padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 12.0,
                }));
            }
        }
    }

    if filtering && total_matches == 0 {
        let empty = container(
            column![
                text("Nenhuma conversa encontrada")
                    .size(11.5)
                    .color(p.muted),
                button(text("Limpar filtro").size(11.0).color(p.accent))
                    .padding([3, 6])
                    .style(icon_btn(p))
                    .on_press(Message::ClearSearch),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([14, 8]);
        tree = tree.push(empty);
    }

    let triage = app.triage_items();
    let mut tree_content = column![].spacing(4).padding([0, 6]);
    if !triage.is_empty() {
        let attention_n = triage
            .iter()
            .filter(|i| matches!(i.kind, TriageKind::Permission | TriageKind::Question))
            .count();
        let hdr_label = if attention_n > 0 {
            format!("Atenção & Ativos ({})", triage.len())
        } else {
            format!("Ativos ({})", triage.len())
        };

        let mut triage_col = column![
            row![
                icon(
                    if attention_n > 0 {
                        Icon::AlertTriangle
                    } else {
                        Icon::Sparkle
                    },
                    11.5,
                    p.accent
                ),
                text(hdr_label).size(11.0).font(SEMIBOLD).color(p.text),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        ]
        .spacing(4);

        for item in triage.into_iter().take(6) {
            let active =
                app.page == Page::Conversation && item.conv_id == app.active_conversation_id;
            let (badge_txt, badge_bg, badge_fg) = match item.kind {
                TriageKind::Permission => ("Permissão", p.accent, p.on_accent),
                TriageKind::Question => ("Pergunta", p.plan_bg, p.plan_text),
                TriageKind::Running => (
                    "Ativo",
                    Color {
                        a: 0.16,
                        ..p.accent
                    },
                    p.accent,
                ),
            };

            let mut item_rows = column![
                row![
                    text(truncate(&item.title, 18))
                        .size(11.5)
                        .font(MEDIUM)
                        .color(p.text)
                        .wrapping(text::Wrapping::None),
                    horizontal_space(),
                    container(
                        text(badge_txt)
                            .size(9.5)
                            .font(MEDIUM)
                            .color(badge_fg)
                            .wrapping(text::Wrapping::None),
                    )
                    .padding([1, 5])
                    .style(chip(badge_bg, 999.0)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            ]
            .spacing(2);

            let meta_line = if let Some(cp) = &item.checkpoint {
                format!("{} · {}", truncate(&item.project_name, 10), truncate(cp, 22))
            } else if let Some(br) = &item.branch {
                let short_br = br.strip_prefix("tucano/").unwrap_or(br);
                format!(
                    "{} · {}",
                    truncate(&item.project_name, 10),
                    truncate(short_br, 16)
                )
            } else {
                truncate(&item.project_name, 26)
            };
            item_rows = item_rows.push(
                text(meta_line)
                    .size(10.0)
                    .color(p.muted)
                    .wrapping(text::Wrapping::None),
            );

            triage_col = triage_col.push(
                button(item_rows)
                    .width(Length::Fill)
                    .padding([5, 7])
                    .style(row_btn(p, active))
                    .on_press(Message::SelectConversation(item.conv_id)),
            );
        }

        tree_content = tree_content.push(
            container(triage_col)
                .width(Length::Fill)
                .padding([7, 8])
                .style(boxed(
                    p.surface,
                    if attention_n > 0 { p.accent } else { p.border },
                    9.0,
                )),
        );
    }

    tree_content = tree_content.push(projects_hdr).push(tree);

    let scroll_tree = scrollable(tree_content)
        .height(Length::Fill)
        .style(thin_scroll(p));

    let footer = container(sidebar_action(
        Icon::Settings,
        "Configurações",
        app.page == Page::Settings,
        Message::SetPage(Page::Settings),
        p,
    ))
    .padding([6, 6]);

    let full = column![body, scroll_tree, footer]
        .width(Length::Fill)
        .height(Length::Fill);

    container(full)
        .width(236)
        .height(Length::Fill)
        .style(fill(p.sidebar))
        .into()
}

fn sidebar_action<'a>(
    glyph: Icon,
    label: &'a str,
    active: bool,
    msg: Message,
    p: Palette,
) -> Element<'a, Message> {
    let fg = if active { p.text } else { p.muted };
    container(
        button(
            row![
                icon(glyph, 14.0, fg),
                text(label)
                    .size(13)
                    .color(if active { p.text } else { p.text_2 }),
            ]
            .spacing(9)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 10])
        .style(row_btn(p, active))
        .on_press(msg),
    )
    .padding([0, 6])
    .into()
}

fn nav_icon<'a>(glyph: Icon, enabled: bool, msg: Message, p: Palette) -> Element<'a, Message> {
    let color = if enabled { p.muted } else { p.border };
    let b = button(icon(glyph, 14.0, color))
        .padding([5, 5])
        .style(icon_btn(p));
    if enabled {
        b.on_press(msg).into()
    } else {
        b.into()
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
