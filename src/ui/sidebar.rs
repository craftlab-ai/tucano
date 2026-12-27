use iced::widget::{
    button, column, container, horizontal_space, image, row, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length, Padding};

use crate::model::Page;
use crate::state::{Message, TucanoApp};
use crate::theme::{chip, fill, icon_btn, row_btn, search_input, thin_scroll, Palette, MEDIUM, SEMIBOLD};
use crate::ui::icons::{icon, Icon};

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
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
            button(icon(Icon::Search, 14.0, if app.search_open { p.text } else { p.muted }))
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
        sidebar_action(Icon::Plus, "Nova conversa", false, Message::NewConversation, p),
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

    let mut body = column![top_controls, nav_actions].spacing(6);

    if app.search_open {
        let search = text_input("Filtrar conversas...", &app.search_query)
            .on_input(Message::SearchChanged)
            .padding([6, 10])
            .size(12)
            .style(search_input(p));
        body = body.push(container(search).padding([2, 8]));
    }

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
        top: 10.0,
        right: 10.0,
        bottom: 2.0,
        left: 10.0,
    });

    let q = app.search_query.to_lowercase();
    let mut tree = column![].spacing(4);

    for proj in &app.projects {
        let is_proj_active = proj.id == app.active_project_id;
        let chevron = if proj.expanded {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let proj_row = row![
            button(
                row![
                    icon(chevron, 12.0, p.muted),
                    icon(Icon::Folder, 14.0, if is_proj_active { p.text } else { p.muted }),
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

        if proj.expanded {
            for conv in app
                .conversations
                .iter()
                .filter(|c| c.project_id == proj.id)
            {
                if !q.is_empty() && !conv.title.to_lowercase().contains(&q) {
                    continue;
                }
                let active = app.page == Page::Conversation && conv.id == app.active_conversation_id;
                let rt = app.conv_runtime(conv.id);
                let is_running = conv.messages.iter().any(|m| m.streaming)
                    || rt.is_some_and(|r| r.running);
                let has_perm = rt.is_some_and(|r| r.pending_permission.is_some());
                let short_title = truncate(&conv.title, if active { 17 } else { 21 });
                let time_str = conv.created.format("%H:%M").to_string();

                let mut label_row = row![].spacing(6).align_y(Alignment::Center);
                if has_perm {
                    label_row = label_row.push(
                        container(text("!").size(9.5).font(MEDIUM).color(p.on_accent))
                            .padding([0, 4])
                            .style(chip(p.accent, 999.0)),
                    );
                } else if is_running {
                    label_row = label_row.push(
                        container(text(""))
                            .width(6)
                            .height(6)
                            .style(chip(p.accent, 999.0)),
                    );
                }
                label_row = label_row
                    .push(
                        text(short_title)
                            .size(12.5)
                            .color(if active { p.text } else { p.text_2 }),
                    )
                    .push(horizontal_space())
                    .push(text(time_str).size(11).color(p.muted));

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

                let mut conv_row = row![
                    button(conv_col)
                        .width(Length::Fill)
                        .padding([6, 8])
                        .style(row_btn(p, active))
                        .on_press(Message::SelectConversation(conv.id)),
                ]
                .spacing(2)
                .align_y(Alignment::Center);

                if active {
                    conv_row = conv_row.push(
                        button(icon(Icon::Fork, 11.0, p.muted))
                            .padding([6, 5])
                            .style(icon_btn(p))
                            .on_press(Message::ForkConversation),
                    );
                }

                conv_row = conv_row.push(
                    button(icon(Icon::Close, 11.0, p.muted))
                        .padding([6, 6])
                        .style(icon_btn(p))
                        .on_press(Message::DeleteConversation(conv.id)),
                );

                tree = tree.push(container(conv_row).padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 12.0,
                }));
            }
        }
    }

    let scroll_tree = scrollable(column![projects_hdr, tree].spacing(4).padding([0, 6]))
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
                text(label).size(13).color(if active { p.text } else { p.text_2 }),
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
