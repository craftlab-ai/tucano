pub mod artifact_pane;
pub mod chat;
pub mod editor;
pub mod fleet;
pub mod icons;
pub mod markdown;
pub mod pages;
pub mod plugins;
pub mod rail;
pub mod sidebar;
pub mod topbar;

use iced::widget::{
    button, column, container, horizontal_space, mouse_area, row, rule, scrollable, stack, text,
    text_editor, text_input,
};
use iced::{highlighter, Alignment, Border, Color, Element, Length, Padding};

use crate::model::{badge_for, Page};
use crate::state::{quick_open_input_id, Message, TucanoApp};
use crate::theme::{
    boxed, chip, code_editor, fill, hairline, icon_btn, row_btn, search_input, secondary_btn,
    selector_btn, shell_card, thin_scroll, Palette, ThemeMode, MEDIUM, MONO,
};
use crate::ui::icons::{icon, icon_box, Icon, SIZE_SM, SIZE_XS};

pub fn view(app: &TucanoApp) -> Element<'_, Message> {
    let p = Palette::of(app.theme_mode);

    let mut cols = row![rail::view(app, p)]
        .width(Length::Fill)
        .height(Length::Fill);

    if app.sidebar_open {
        cols = cols
            .push(rule::Rule::vertical(1).style(hairline(p)))
            .push(sidebar::view(app, p));
    }

    let center_pane: Element<'_, Message> = match app.page {
        Page::Conversation => column![
            topbar::center_header(app, p),
            rule::Rule::horizontal(1).style(hairline(p)),
            chat::view(app, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        Page::Plugins => column![
            topbar::page_header(app, p),
            rule::Rule::horizontal(1).style(hairline(p)),
            plugins::view(app, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        Page::Automations | Page::Customizations | Page::Settings => column![
            topbar::page_header(app, p),
            rule::Rule::horizontal(1).style(hairline(p)),
            pages::view(app, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
    };

    let center_card = container(center_pane)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(shell_card(p.bg, p));

    let mut cards_row = row![center_card]
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: 6.0,
            right: 6.0,
            bottom: 0.0,
            left: if app.sidebar_open { 2.0 } else { 6.0 },
        });

    if app.shows_artifact_pane() {
        let right_card = container(artifact_pane::view(app, p))
            .width(Length::Fixed(app.panel_width))
            .height(Length::Fill)
            .clip(true)
            .style(shell_card(p.panel, p));

        cards_row = cards_row
            .push(panel_splitter(app, p))
            .push(right_card);
    }

    cols = cols.push(cards_row);

    let base: Element<'_, Message> = container(
        column![
            cols.height(Length::Fill),
            status_bar(app, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(fill(p.shell_frame))
    .into();

    if app.quick_open {
        stack![base, quick_open_overlay(app, p)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else if app.fleet_open {
        stack![base, fleet::view(app, p)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        base
    }
}

fn panel_splitter<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let active = app.panel_dragging;
    let hovered = app.panel_splitter_hovered;
    let bg_color = if active {
        Color {
            a: 0.14,
            ..p.accent
        }
    } else if hovered {
        p.hover
    } else {
        Color::TRANSPARENT
    };

    let line_color = if active {
        p.accent
    } else if hovered {
        p.accent_hover
    } else {
        Color::TRANSPARENT
    };

    let line = container(text(""))
        .width(Length::Fixed(if active || hovered { 2.0 } else { 1.0 }))
        .height(Length::Fill)
        .style(fill(line_color));

    let handle = container(line)
        .width(Length::Fixed(6.0))
        .height(Length::Fill)
        .center_x(Length::Fixed(6.0))
        .style(fill(bg_color));

    mouse_area(handle)
        .on_enter(Message::PanelSplitterHover(true))
        .on_exit(Message::PanelSplitterHover(false))
        .on_press(Message::PanelResizeStart)
        .on_release(Message::PanelResizeEnd)
        .interaction(iced::mouse::Interaction::ResizingHorizontally)
        .into()
}

fn quick_open_overlay<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let input = text_input("Abrir arquivo por nome ou caminho (Ctrl+P)...", &app.quick_open_query)
        .id(quick_open_input_id())
        .on_input(Message::QuickOpenQueryChanged)
        .on_submit(Message::PopupAccept)
        .padding([7, 10])
        .size(13)
        .style(search_input(p));

    let hdr = row![
        icon(Icon::Search, SIZE_SM, p.accent),
        input,
        button(icon_box(Icon::Close, SIZE_SM, 24.0, p.muted))
            .padding([6, 7])
            .style(icon_btn(p))
            .on_press(Message::CloseQuickOpen),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut list = column![].spacing(2);
    if app.quick_open_results.is_empty() {
        list = list.push(
            container(text("Nenhum arquivo encontrado.").size(12).color(p.muted)).padding([10, 8]),
        );
    } else {
        for (idx, m) in app.quick_open_results.iter().enumerate() {
            let selected = idx == app.quick_open_index;
            let badge = badge_for(&m.path, false);
            let file_name = m
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&m.rel_path);
            let item = row![
                button(
                    row![
                        container(text(badge).size(9.5).font(MONO).color(p.badge_text))
                            .padding([1, 5])
                            .style(chip(p.badge_bg, 3.0)),
                        column![
                            text(file_name)
                                .size(12.0)
                                .font(MEDIUM)
                                .color(if selected { p.text } else { p.text_2 }),
                            text(&m.rel_path).size(10.5).font(MONO).color(p.muted),
                        ]
                        .spacing(1),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(row_btn(p, selected))
                .on_press(Message::QuickOpenSelect(m.path.clone())),
                button(icon_box(Icon::ArrowRight, SIZE_XS, 20.0, p.muted))
                    .padding([5, 5])
                    .style(icon_btn(p))
                    .on_press(Message::QuickOpenPreviewHighlight(idx)),
            ]
            .spacing(2)
            .align_y(Alignment::Center);
            list = list.push(item);
        }
    }

    let left_pane = container(
        scrollable(list)
            .height(Length::Fill)
            .style(thin_scroll(p)),
    )
    .width(340)
    .height(Length::Fill);

    let preview_pane: Element<'a, Message> = if let Some(path) = &app.quick_open_preview_path {
        let rel = path
            .strip_prefix(app.active_cwd())
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let syntax = crate::ui::editor::extension_to_syntax(path);
        let hl_theme = match app.theme_mode {
            ThemeMode::Dark => highlighter::Theme::Base16Ocean,
            ThemeMode::Light => highlighter::Theme::InspiredGitHub,
        };
        let mut p_hdr = row![
            text(rel).size(11.0).font(MONO).color(p.text_2),
            horizontal_space(),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if let Some(note) = &app.quick_open_preview_note {
            p_hdr = p_hdr.push(text(note).size(10.0).color(p.muted));
        }
        p_hdr = p_hdr.push(
            button(text("Abrir").size(11.0))
                .padding([3, 9])
                .style(secondary_btn(p))
                .on_press(Message::QuickOpenSelect(path.clone())),
        );

        let editor_preview = text_editor(&app.quick_open_preview_content)
            .on_action(Message::QuickOpenPreviewAction)
            .font(MONO)
            .size(11.5)
            .padding([8, 10])
            .highlight(syntax, hl_theme)
            .style(code_editor(p, 0.25))
            .height(Length::Fill);

        column![
            container(p_hdr).padding([4, 8]).style(fill(p.panel)),
            rule::Rule::horizontal(1).style(hairline(p)),
            editor_preview,
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        container(text("Selecione um arquivo para preview.").size(12).color(p.muted))
            .center(Length::Fill)
            .into()
    };

    let body = row![
        left_pane,
        rule::Rule::vertical(1).style(hairline(p)),
        container(preview_pane)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(fill(p.bg)),
    ]
    .height(380)
    .spacing(8);

    let modal = mouse_area(
        container(
            column![
                hdr,
                rule::Rule::horizontal(1).style(hairline(p)),
                body,
            ]
            .spacing(8),
        )
        .width(860)
        .max_height(480)
        .padding(12)
        .style(boxed(p.surface, p.border, 12.0)),
    )
    .on_press(Message::Noop);

    let backdrop = container(
        container(modal).padding(Padding {
            top: 56.0,
            right: 24.0,
            bottom: 24.0,
            left: 24.0,
        }),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .style(fill(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.42)));

    mouse_area(backdrop)
        .on_press(Message::CloseQuickOpen)
        .into()
}

fn status_bar<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let mut left = row![].spacing(8).align_y(Alignment::Center);

    if app.agy_quotas.is_empty() {
        let msg = if app.agy_loading_usage {
            "Carregando cota Antigravity...".to_string()
        } else if let Some(err) = &app.agy_usage_error {
            format!("Cota indisponível: {}", err)
        } else if app.agy_available {
            "Cota Antigravity indisponível".to_string()
        } else {
            "CLI `agy` não encontrada".to_string()
        };
        left = left.push(text(msg).size(11).color(p.muted).wrapping(text::Wrapping::None));
    } else {
        for q in app.agy_quotas.iter().filter(|q| q.remaining != "disabled").take(3) {
            let short_bucket = if q.bucket.contains("Gemini") {
                "Gemini"
            } else if q.bucket.contains("Claude") {
                "Claude/GPT"
            } else {
                q.bucket.as_str()
            };
            let short_win = if q.window.contains("Five Hour") {
                "5h"
            } else if q.window.contains("Weekly") {
                "Sem"
            } else {
                q.window.as_str()
            };
            let pct_color = if q.remaining == "0%" {
                p.minus
            } else {
                p.text_2
            };
            left = left.push(
                row![
                    text(format!("{} {}", short_bucket, short_win))
                        .size(11)
                        .color(p.muted)
                        .wrapping(text::Wrapping::None),
                    text(&q.remaining)
                        .size(11)
                        .font(MONO)
                        .color(pct_color)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
    }

    let refresh_btn = button(icon_box(Icon::Refresh, SIZE_XS, 22.0, p.muted))
        .padding([3, 5])
        .style(icon_btn(p))
        .on_press(Message::RefreshAgy);
    left = left.push(refresh_btn);

    let (context_used, context_size) = app.active_context();
    if app.acp_reconnecting.is_some() {
        let attempt = app.acp_reconnecting.unwrap_or(1);
        left = left.push(
            container(
                text(format!("Reconectando ACP (tentativa {}/5)...", attempt))
                    .size(11)
                    .color(p.badge_text)
                    .wrapping(text::Wrapping::None),
            )
            .padding([1, 6])
            .style(chip(p.badge_bg, 4.0)),
        );
    } else if context_size > 0 {
        let used_k = context_used / 1000;
        let size_lbl = if context_size >= 1_000_000 {
            format!("{}M", context_size / 1_000_000)
        } else {
            format!("{}k", context_size / 1000)
        };
        left = left.push(
            row![
                text("Ctx").size(11).color(p.muted).wrapping(text::Wrapping::None),
                text(format!("{}k/{}", used_k, size_lbl))
                    .size(11)
                    .font(MONO)
                    .color(p.text_2)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }

    let account_el: Element<'a, Message> = if !app.agy_families.is_empty() {
        let mut r = row![].spacing(6).align_y(Alignment::Center);
        if let Some(tier) = &app.agy_tier {
            r = r.push(
                container(
                    text(tier)
                        .size(10.5)
                        .color(p.plan_text)
                        .wrapping(text::Wrapping::None),
                )
                .padding([1, 6])
                .style(crate::theme::chip(p.plan_bg, 4.0)),
            );
        }
        r.push(icon(Icon::User, SIZE_XS, p.ok))
            .push(
                text("Conta Google")
                    .size(11)
                    .font(MEDIUM)
                    .color(p.ok)
                    .wrapping(text::Wrapping::None),
            )
            .into()
    } else {
        button(
            row![
                icon(Icon::User, SIZE_XS, p.accent),
                text("Entrar com Google")
                    .size(11)
                    .font(MEDIUM)
                    .color(p.accent)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([2, 8])
        .style(selector_btn(p))
        .on_press(Message::AgyLogin)
        .into()
    };

    container(
        row![
            container(left).width(Length::Fill).clip(true),
            container(account_el).padding(Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: 8.0,
            }),
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(24)
    .padding([0, 12])
    .align_y(Alignment::Center)
    .style(fill(p.shell_frame))
    .into()
}

/// Renders prose with inline `` `code` `` segments styled as Antigravity dark/light chips.
pub fn inline_prose<'a>(body: &'a str, p: Palette, size: f32) -> Element<'a, Message> {
    use iced::widget::{rich_text, span};

    let mut spans: Vec<iced::widget::text::Span<'a, Message, iced::Font>> = Vec::new();
    let mut is_code = false;

    for part in body.split('`') {
        if !part.is_empty() {
            if is_code {
                spans.push(
                    span(part)
                        .font(MONO)
                        .color(p.code_text)
                        .background(p.code_bg)
                        .border(Border {
                            color: p.border,
                            width: 1.0,
                            radius: 4.0.into(),
                        })
                        .padding([1, 5]),
                );
            } else {
                spans.push(span(part).color(p.text));
            }
        }
        is_code = !is_code;
    }

    if spans.is_empty() {
        return text("").size(size).into();
    }

    rich_text(spans).size(size).into()
}
