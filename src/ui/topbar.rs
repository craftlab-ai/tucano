use iced::widget::{button, container, horizontal_space, image, row, text};
use iced::{Alignment, Element, Length};

use crate::model::Page;
use crate::state::{Message, TucanoApp};
use crate::theme::{chip, fill, icon_btn, pill_tab, secondary_btn, selector_btn, Palette, ThemeMode, MEDIUM, MONO};
use crate::ui::icons::{icon, icon_box, Icon, SIZE_SM, SIZE_XS};

pub fn center_header<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let proj_name = app
        .active_project()
        .map(|pr| pr.name.as_str())
        .unwrap_or("Workspace");
    let conv_title = app
        .active_conversation()
        .map(|c| c.title.as_str())
        .unwrap_or("Nova conversa");

    let mut left = row![].spacing(6).align_y(Alignment::Center);

    if !app.sidebar_open {
        left = left
            .push(
                button(image(app.logo_handle.clone()).width(18).height(18))
                    .padding(4)
                    .style(icon_btn(p))
                    .on_press(Message::ToggleSidebar),
            )
            .push(nav_button(Icon::PanelLeft, true, Message::ToggleSidebar, p));

        let attention = app.attention_count();
        if attention > 0 {
            left = left.push(
                button(
                    container(
                        text(format!("! {}", attention))
                            .size(10.5)
                            .font(MEDIUM)
                            .color(p.on_accent)
                            .wrapping(text::Wrapping::None),
                    )
                    .padding([2, 6])
                    .style(chip(p.accent, 999.0)),
                )
                .padding(0)
                .style(icon_btn(p))
                .on_press(Message::JumpToNextAttention),
            );
        }

        left = left
            .push(nav_button(Icon::ArrowLeft, app.can_nav_back(), Message::NavBack, p))
            .push(nav_button(
                Icon::ArrowRight,
                app.can_nav_forward(),
                Message::NavForward,
                p,
            ));
    }

    let proj_max = if app.panel_open { 12 } else { 18 };
    let conv_max = if app.panel_open { 18 } else { 28 };
    left = left
        .push(
            container(
                row![
                    text(truncate_tail(proj_name, proj_max))
                        .size(11.5)
                        .color(p.muted)
                        .wrapping(text::Wrapping::None),
                    text("/").size(11.5).color(p.muted).wrapping(text::Wrapping::None),
                    text(truncate_tail(conv_title, conv_max))
                        .size(12.0)
                        .font(MEDIUM)
                        .color(p.text)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .height(26)
            .padding([0, 9])
            .align_y(Alignment::Center)
            .style(crate::theme::boxed(p.pill, p.border, 6.0)),
        )
        .push(
            button(icon_box(Icon::Plus, SIZE_SM, 26.0, p.muted))
                .padding(0)
                .style(icon_btn(p))
                .on_press(Message::NewConversation),
        );

    let wt_branch = app
        .active_conversation()
        .and_then(|c| c.worktree_branch.as_deref());

    if let Some(br) = wt_branch {
        let short_br = br.strip_prefix("tucano/").unwrap_or(br);
        left = left.push(
            container(
                row![
                    icon(Icon::GitBranch, SIZE_XS, p.plan_text),
                    text(truncate_tail(short_br, 16))
                        .size(10.5)
                        .font(MONO)
                        .color(p.plan_text),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([2, 7])
            .style(chip(p.plan_bg, 5.0)),
        );
    }

    if let Some(notice) = &app.worktree_notice {
        let is_err = notice.starts_with("Erro") || notice.starts_with("Conflito");
        left = left.push(
            container(
                text(truncate_tail(notice, 28))
                    .size(10.5)
                    .color(if is_err { p.minus } else { p.ok }),
            )
            .padding([2, 6])
            .style(chip(if is_err { p.del_bg } else { p.ok_bg }, 4.0)),
        );
    }

    let fork_btn = button(
        row![
            icon(Icon::Fork, SIZE_SM, p.muted),
            text("Fork").size(11.5).wrapping(text::Wrapping::None),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .height(26)
    .padding([0, 8])
    .style(pill_tab(p, false))
    .on_press(Message::ForkConversation);

    let fleet_btn = button(
        row![
            icon(Icon::List, SIZE_SM, if app.fleet_open { p.accent } else { p.muted }),
            text("Frota").size(11.5).wrapping(text::Wrapping::None),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .height(26)
    .padding([0, 8])
    .style(pill_tab(p, app.fleet_open))
    .on_press(Message::ToggleFleet);

    let overview_btn = button(
        row![
            icon(Icon::Overview, SIZE_SM, if app.overview_open { p.text } else { p.muted }),
            text("Visão Geral").size(11.5).wrapping(text::Wrapping::None),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .height(26)
    .padding([0, 8])
    .style(pill_tab(p, app.overview_open))
    .on_press(Message::ToggleOverview);

    let panel_btn = button(
        row![
            icon(Icon::PanelRight, SIZE_SM, if app.panel_open { p.text } else { p.muted }),
            text(if app.panel_open { "Painel" } else { "Abrir painel" })
                .size(11.5)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .height(26)
    .padding([0, 8])
    .style(pill_tab(p, app.panel_open))
    .on_press(Message::TogglePanel);

    let theme_icon = match app.theme_mode {
        ThemeMode::Dark => Icon::Sun,
        ThemeMode::Light => Icon::Moon,
    };
    let theme_btn = button(icon_box(theme_icon, SIZE_SM, 26.0, p.muted))
        .width(26)
        .height(26)
        .padding(0)
        .style(pill_tab(p, false))
        .on_press(Message::ToggleTheme);

    let mut bar = row![left, horizontal_space()].spacing(6).align_y(Alignment::Center);

    if wt_branch.is_some() {
        bar = bar
            .push(
                button(
                    row![
                        icon(Icon::GitMerge, SIZE_SM, p.text),
                        text("Mesclar").size(11.5).wrapping(text::Wrapping::None),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .style(secondary_btn(p))
                .on_press(Message::MergeActiveWorktree),
            )
            .push(
                button(
                    row![
                        icon(Icon::Trash, SIZE_SM, p.minus),
                        text("Limpar")
                            .size(11.5)
                            .color(p.minus)
                            .wrapping(text::Wrapping::None),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .style(secondary_btn(p))
                .on_press(Message::RemoveActiveWorktree),
            );
    }

    let bar = bar
        .push(fork_btn)
        .push(fleet_btn)
        .push(overview_btn)
        .push(panel_btn)
        .push(theme_btn)
        .width(Length::Fill);

    container(bar)
        .height(36)
        .padding([0, 10])
        .align_y(Alignment::Center)
        .style(fill(p.shell_frame))
        .into()
}

pub fn page_header<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let title = match app.page {
        Page::Automations => "Automações",
        Page::Customizations => "Customizações",
        Page::Plugins => "Plugins",
        Page::Settings => "Configurações",
        Page::Conversation => "Conversa",
    };

    let mut left = row![].spacing(6).align_y(Alignment::Center);
    if !app.sidebar_open {
        left = left.push(nav_button(Icon::PanelLeft, true, Message::ToggleSidebar, p));
    }
    left = left
        .push(text("Tucano").size(13).color(p.muted))
        .push(text("/").size(13).color(p.muted))
        .push(text(title).size(13).font(MEDIUM).color(p.text));

    let back_to_chat = button(text("Voltar ao chat").size(12))
        .padding([5, 10])
        .style(selector_btn(p))
        .on_press(Message::SetPage(Page::Conversation));

    let theme_icon = match app.theme_mode {
        ThemeMode::Dark => Icon::Sun,
        ThemeMode::Light => Icon::Moon,
    };
    let theme_btn = button(icon_box(theme_icon, SIZE_SM, 26.0, p.muted))
        .width(26)
        .height(26)
        .padding(0)
        .style(pill_tab(p, false))
        .on_press(Message::ToggleTheme);

    container(
        row![left, horizontal_space(), back_to_chat, theme_btn]
            .spacing(8)
            .align_y(Alignment::Center),
    )
    .height(40)
    .padding([0, 14])
    .align_y(Alignment::Center)
    .style(fill(p.shell_frame))
    .into()
}

fn nav_button<'a>(glyph: Icon, enabled: bool, msg: Message, p: Palette) -> Element<'a, Message> {
    let color = if enabled { p.text_2 } else { p.border };
    let b = button(icon_box(glyph, SIZE_SM, 26.0, color))
        .width(26)
        .height(26)
        .padding(0)
        .style(icon_btn(p));
    if enabled {
        b.on_press(msg).into()
    } else {
        b.into()
    }
}

fn truncate_tail(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars || max_chars <= 3 {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_long_header_titles_safely_on_utf8() {
        assert_eq!(truncate_tail("Conversa curta", 26), "Conversa curta");
        let long = "Refatoração completa de integração ACP com múltiplas sessões";
        let out = truncate_tail(long, 26);
        assert!(out.ends_with("..."));
        assert_eq!(out.chars().count(), 26);
    }
}
