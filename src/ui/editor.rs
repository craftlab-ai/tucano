use std::path::Path;

use iced::widget::{button, column, container, horizontal_space, row, rule, scrollable, text, text_editor};
use iced::{highlighter, Alignment, Border, Color, Element, Length, Theme};

use crate::lsp::{DiagSeverity, LspStatus};
use crate::model::badge_for;
use crate::state::{Message, TucanoApp};
use crate::theme::{
    boxed, chip, fill, hairline, icon_btn, primary_btn, secondary_btn, tab_btn, thin_scroll,
    Palette, ThemeMode, MEDIUM, MONO,
};
use crate::ui::icons::{icon, Icon};

pub fn extension_to_syntax(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => "rs",
        Some("js" | "mjs" | "cjs") => "js",
        Some("ts") => "ts",
        Some("tsx") => "tsx",
        Some("jsx") => "jsx",
        Some("html" | "htm") => "html",
        Some("css") => "css",
        Some("json") => "json",
        Some("toml") => "toml",
        Some("py") => "py",
        Some("md") => "md",
        Some("ps1") => "ps1",
        Some("sh") => "sh",
        Some("yaml" | "yml") => "yaml",
        Some("sql") => "sql",
        Some("go") => "go",
        Some("c") => "c",
        Some("h") => "h",
        Some("cpp") => "cpp",
        Some("java") => "java",
        Some("xml") => "xml",
        _ => "txt",
    }
}

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    if app.editor_tabs.is_empty() {
        let mut empty_col = column![
            icon(Icon::Code, 28.0, p.muted),
            text("Nenhum arquivo aberto").size(14).font(MEDIUM).color(p.text),
            text("Pressione Ctrl+P para busca rápida ou clique em um arquivo na aba Arquivos.")
                .size(12)
                .color(p.muted),
            button(
                row![
                    icon(Icon::Search, 12.0, p.text),
                    text("Abrir arquivo (Ctrl+P)").size(12),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 12])
            .style(secondary_btn(p))
            .on_press(Message::ToggleQuickOpen),
        ]
        .spacing(10)
        .align_x(Alignment::Center);

        if let Some(notice) = &app.editor_notice {
            empty_col = empty_col.push(
                container(text(notice).size(11.5).color(p.badge_text))
                    .padding([4, 10])
                    .style(chip(p.badge_bg, 6.0)),
            );
        }

        return container(empty_col).padding(24).center(Length::Fill).into();
    }

    let active_id = app.active_editor_tab.unwrap_or(app.editor_tabs[0].id);

    // Tab strip
    let mut tab_strip = row![].spacing(3).align_y(Alignment::Center);
    for tab in &app.editor_tabs {
        let is_active = tab.id == active_id;
        let badge = badge_for(&tab.path, false);

        let mut label_row = row![
            container(
                text(badge)
                    .size(9.0)
                    .font(MONO)
                    .color(p.badge_text)
                    .wrapping(text::Wrapping::None),
            )
            .padding([1, 4])
            .style(chip(p.badge_bg, 3.0)),
            text(&tab.name)
                .size(11.5)
                .font(if is_active { MEDIUM } else { iced::Font::DEFAULT })
                .color(if is_active { p.text } else { p.text_2 })
                .wrapping(text::Wrapping::None),
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        if tab.dirty {
            label_row = label_row.push(
                container(text(""))
                    .width(6)
                    .height(6)
                    .style(chip(p.accent, 999.0)),
            );
        }

        let tab_item = row![
            button(label_row)
                .padding([4, 6])
                .style(tab_btn(p, is_active))
                .on_press(Message::SelectEditorTab(tab.id)),
            button(icon(Icon::Close, 10.5, p.muted))
                .padding([4, 4])
                .style(icon_btn(p))
                .on_press(Message::CloseEditorTab(tab.id)),
        ]
        .spacing(1)
        .align_y(Alignment::Center);

        tab_strip = tab_strip.push(tab_item);
    }

    let tab_bar = container(
        scrollable(tab_strip)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(0).scroller_width(3),
            ))
            .style(thin_scroll(p)),
    )
    .padding([4, 8])
    .width(Length::Fill)
    .style(fill(p.sidebar));

    let active_tab = app
        .editor_tabs
        .iter()
        .find(|t| t.id == active_id)
        .unwrap_or(&app.editor_tabs[0]);

    let syntax = extension_to_syntax(&active_tab.path);
    let hl_theme = match app.theme_mode {
        ThemeMode::Dark => highlighter::Theme::Base16Ocean,
        ThemeMode::Light => highlighter::Theme::InspiredGitHub,
    };

    let rel_path_full = active_tab
        .path
        .strip_prefix(&app.active_cwd())
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| active_tab.path.display().to_string());

    let (line_idx, col_idx) = active_tab.content.cursor_position();
    let is_html = active_tab
        .path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));

    let diags: &[crate::lsp::LspDiagnostic] = app
        .lsp_diagnostics
        .get(&active_tab.path)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let err_count = diags
        .iter()
        .filter(|d| d.severity == DiagSeverity::Error)
        .count();
    let warn_count = diags
        .iter()
        .filter(|d| d.severity == DiagSeverity::Warning)
        .count();

    let segments = breadcrumb_segments(&rel_path_full);
    let last_idx = segments.len().saturating_sub(1);
    let mut breadcrumb_row = row![].spacing(4).align_y(Alignment::Center);
    for (idx, seg) in segments.into_iter().enumerate() {
        if idx > 0 {
            breadcrumb_row = breadcrumb_row.push(
                text("/")
                    .size(10.5)
                    .font(MONO)
                    .color(p.muted)
                    .wrapping(text::Wrapping::None),
            );
        }
        let is_file = idx == last_idx;
        breadcrumb_row = breadcrumb_row.push(
            text(seg)
                .size(if is_file { 11.5 } else { 11.0 })
                .font(if is_file { MEDIUM } else { MONO })
                .color(if is_file { p.text } else { p.muted })
                .wrapping(text::Wrapping::None),
        );
    }

    let breadcrumb_bar = scrollable(breadcrumb_row)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(2),
        ))
        .width(Length::Fill)
        .style(thin_scroll(p));

    let mut path_row = row![breadcrumb_bar]
        .spacing(6)
        .width(Length::Fill)
        .align_y(Alignment::Center);

    if is_html {
        path_row = path_row.push(
            button(
                row![
                    icon(Icon::ExternalLink, 11.0, p.text),
                    text("Navegador").size(11).wrapping(text::Wrapping::None),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 8])
            .style(secondary_btn(p))
            .on_press(Message::OpenFileInBrowser(active_tab.path.clone())),
        );
    }

    path_row = path_row.push(
        button(
            row![
                icon(
                    Icon::Save,
                    11.5,
                    if active_tab.dirty {
                        p.on_accent
                    } else {
                        p.text
                    },
                ),
                text(if active_tab.dirty {
                    "Salvar* (Ctrl+S)"
                } else {
                    "Salvar (Ctrl+S)"
                })
                .size(11)
                .wrapping(text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([3, 9])
        .style({
            let is_dirty = active_tab.dirty;
            move |t, s| {
                if is_dirty {
                    primary_btn(p)(t, s)
                } else {
                    secondary_btn(p)(t, s)
                }
            }
        })
        .on_press(Message::SaveActiveEditorTab),
    );

    let actions_row = row![
        button(
            row![
                icon(Icon::Sparkle, 11.0, p.text),
                text("Enviar seleção")
                    .size(10.5)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([3, 8])
        .style(secondary_btn(p))
        .on_press(Message::SendSelectionToChat),
        button(
            text("Definição F12")
                .size(10.5)
                .wrapping(text::Wrapping::None),
        )
        .padding([3, 7])
        .style(secondary_btn(p))
        .on_press(Message::LspRequestDefinition),
        button(text("Hover").size(10.5).wrapping(text::Wrapping::None))
            .padding([3, 7])
            .style(secondary_btn(p))
            .on_press(Message::LspRequestHover),
        button(
            text("Completar")
                .size(10.5)
                .wrapping(text::Wrapping::None),
        )
        .padding([3, 7])
        .style(secondary_btn(p))
        .on_press(Message::LspRequestCompletion),
        button(
            text("Renomear F2")
                .size(10.5)
                .wrapping(text::Wrapping::None),
        )
        .padding([3, 7])
        .style(secondary_btn(p))
        .on_press(Message::LspOpenRename),
        button(
            row![
                icon(Icon::Search, 10.5, p.text),
                text("Buscar Ctrl+F")
                    .size(10.5)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([3, 7])
        .style(tab_btn(p, app.editor_find_open))
        .on_press(Message::ToggleEditorFind),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let actions_bar = scrollable(actions_row)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(3),
        ))
        .width(Length::Fill)
        .style(thin_scroll(p));

    let toolbar = container(column![path_row, actions_bar].spacing(5).width(Length::Fill))
        .padding([6, 10])
        .width(Length::Fill)
        .style(fill(p.surface));

    let mut meta_left = row![
        container(
            text(syntax.to_ascii_uppercase())
                .size(9.5)
                .font(MONO)
                .color(p.plan_text)
                .wrapping(text::Wrapping::None),
        )
        .padding([1, 5])
        .style(chip(p.plan_bg, 4.0)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if app.lsp_enabled {
        if let Some((kind, status)) = app.lsp_status_for_path(&active_tab.path) {
            let lbl = match status {
                LspStatus::Starting => format!("LSP: {}...", kind.label()),
                LspStatus::Ready => kind.label().to_string(),
                LspStatus::Unavailable => "LSP n/d".into(),
                LspStatus::Error(_) => "LSP erro".into(),
            };
            meta_left = meta_left.push(
                container(
                    text(lbl)
                        .size(9.5)
                        .font(MONO)
                        .color(p.badge_text)
                        .wrapping(text::Wrapping::None),
                )
                .padding([1, 5])
                .style(chip(p.badge_bg, 4.0)),
            );
        }
    }

    if !diags.is_empty() {
        let diag_color = if err_count > 0 { p.minus } else { p.accent };
        let diag_bg = if err_count > 0 { p.del_bg } else { p.plan_bg };
        meta_left = meta_left.push(
            button(
                row![
                    icon(Icon::AlertTriangle, 10.5, diag_color),
                    text(format!("{}E · {}W", err_count, warn_count))
                        .size(10.0)
                        .font(MONO)
                        .color(diag_color)
                        .wrapping(text::Wrapping::None),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([1, 6])
            .style(move |_, _| button::Style {
                background: Some(diag_bg.into()),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 4.0.into(),
                },
                text_color: diag_color,
                ..Default::default()
            })
            .on_press(Message::ToggleEditorProblems),
        );
    }

    if let Some(notice) = &app.editor_notice {
        let is_err = notice.starts_with("Erro")
            || notice.starts_with("Arquivo binário")
            || notice.starts_with("Arquivo muito grande");
        meta_left = meta_left.push(
            container(
                text(notice)
                    .size(10.5)
                    .color(if is_err { p.minus } else { p.ok })
                    .wrapping(text::Wrapping::None),
            )
            .padding([1, 6])
            .style(chip(if is_err { p.del_bg } else { p.ok_bg }, 4.0)),
        );
    }

    let meta_left_scroll = scrollable(meta_left)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(2),
        ))
        .width(Length::Fill)
        .style(thin_scroll(p));

    let meta_bar = container(
        row![
            meta_left_scroll,
            text(format!("Ln {}, Col {}", line_idx + 1, col_idx + 1))
                .size(10.5)
                .font(MONO)
                .color(p.muted)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(8)
        .width(Length::Fill)
        .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .width(Length::Fill)
    .style(fill(p.sidebar));

    let tab_id = active_tab.id;
    let editor = text_editor(&active_tab.content)
        .on_action(move |action| Message::EditorAction(tab_id, action))
        .font(MONO)
        .size(12.5)
        .padding([10, 12])
        .highlight(syntax, hl_theme)
        .style(editor_style(p))
        .height(Length::Fill);

    let mut body_col = column![
        tab_bar,
        rule::Rule::horizontal(1).style(hairline(p)),
        toolbar,
        rule::Rule::horizontal(1).style(hairline(p)),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    if app.editor_find_open {
        let matches = app.editor_find_matches();
        let count_lbl = if app.editor_find_query.trim().is_empty() {
            "0/0".to_string()
        } else if matches.is_empty() {
            "0/0".to_string()
        } else {
            format!("{}/{}", (app.editor_find_index % matches.len()) + 1, matches.len())
        };
        let find_bar = container(
            row![
                icon(Icon::Search, 12.0, p.muted),
                iced::widget::text_input("Buscar no arquivo (Ctrl+F)...", &app.editor_find_query)
                    .on_input(Message::EditorFindQueryChanged)
                    .on_submit(Message::EditorFindNext)
                    .padding([4, 8])
                    .size(12.0)
                    .font(MONO)
                    .width(Length::Fill),
                text(count_lbl)
                    .size(10.5)
                    .font(MONO)
                    .color(p.muted)
                    .wrapping(text::Wrapping::None),
                button(icon(Icon::ArrowUp, 11.5, p.text))
                    .padding([4, 5])
                    .style(secondary_btn(p))
                    .on_press(Message::EditorFindPrev),
                button(icon(Icon::ArrowDown, 11.5, p.text))
                    .padding([4, 5])
                    .style(secondary_btn(p))
                    .on_press(Message::EditorFindNext),
                button(icon(Icon::Close, 11.5, p.muted))
                    .padding([4, 5])
                    .style(icon_btn(p))
                    .on_press(Message::CloseEditorFind),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(fill(p.sidebar));
        body_col = body_col
            .push(find_bar)
            .push(rule::Rule::horizontal(1).style(hairline(p)));
    }

    if app.lsp_rename_open {
        let rename_bar = container(
            row![
                text("Renomear símbolo:").size(11.5).font(MEDIUM).color(p.text),
                iced::widget::text_input("Novo nome...", &app.lsp_rename_input)
                    .on_input(Message::LspRenameInputChanged)
                    .on_submit(Message::LspSubmitRename)
                    .padding([4, 8])
                    .size(12)
                    .font(MONO)
                    .width(Length::Fixed(220.0)),
                button(text("Aplicar").size(11))
                    .padding([4, 10])
                    .style(primary_btn(p))
                    .on_press(Message::LspSubmitRename),
                button(text("Cancelar").size(11))
                    .padding([4, 8])
                    .style(secondary_btn(p))
                    .on_press(Message::LspDismissPopups),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(fill(p.surface));
        body_col = body_col
            .push(rename_bar)
            .push(rule::Rule::horizontal(1).style(hairline(p)));
    }

    if let Some(hover) = &app.lsp_hover_text {
        let preview: String = hover.chars().take(600).collect();
        let hover_bar = container(
            row![
                column![
                    text("Hover LSP").size(10.5).font(MEDIUM).color(p.badge_text),
                    text(preview).size(11.5).font(MONO).color(p.text),
                ]
                .spacing(3)
                .width(Length::Fill),
                button(icon(Icon::Close, 11.0, p.muted))
                    .padding([2, 4])
                    .style(icon_btn(p))
                    .on_press(Message::LspDismissPopups),
            ]
            .spacing(8)
            .align_y(Alignment::Start),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(fill(p.surface));
        body_col = body_col
            .push(hover_bar)
            .push(rule::Rule::horizontal(1).style(hairline(p)));
    }

    if !app.lsp_completions.is_empty() {
        let mut comp_col = column![
            row![
                text(format!("Sugestões LSP ({})", app.lsp_completions.len()))
                    .size(10.5)
                    .font(MEDIUM)
                    .color(p.badge_text),
                horizontal_space(),
                button(icon(Icon::Close, 10.5, p.muted))
                    .padding([2, 4])
                    .style(icon_btn(p))
                    .on_press(Message::LspDismissPopups),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(2);

        for (idx, item) in app.lsp_completions.iter().take(8).enumerate() {
            let mut r = row![
                text(&item.label).size(11.5).font(MONO).color(p.text),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            if let Some(det) = &item.detail {
                r = r.push(text(det).size(10.5).color(p.muted));
            }
            comp_col = comp_col.push(
                button(r)
                    .width(Length::Fill)
                    .padding([3, 6])
                    .style(tab_btn(p, idx == app.lsp_completion_selected))
                    .on_press(Message::LspAcceptCompletion(idx)),
            );
        }

        let comp_box = container(comp_col)
            .padding([6, 10])
            .width(Length::Fill)
            .style(fill(p.surface));
        body_col = body_col
            .push(comp_box)
            .push(rule::Rule::horizontal(1).style(hairline(p)));
    }

    if let Some(confirm_tab) = app
        .confirm_close_tab
        .and_then(|cid| app.editor_tabs.iter().find(|t| t.id == cid))
    {
        let prompt = if confirm_tab.id == active_tab.id {
            "Alterações não salvas — fechar mesmo assim?".to_string()
        } else {
            format!(
                "Alterações não salvas em {} — fechar mesmo assim?",
                confirm_tab.name
            )
        };
        let confirm_bar = container(
            row![
                icon(Icon::AlertTriangle, 12.5, p.accent),
                text(prompt).size(11.5).color(p.text).width(Length::Fill),
                button(text("Descartar").size(11.0).color(p.minus))
                    .padding([3, 9])
                    .style(secondary_btn(p))
                    .on_press(Message::ConfirmCloseEditorTab(confirm_tab.id)),
                button(text("Cancelar").size(11.0))
                    .padding([3, 9])
                    .style(secondary_btn(p))
                    .on_press(Message::CancelCloseEditorTab),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(fill(p.del_bg));

        body_col = body_col
            .push(confirm_bar)
            .push(rule::Rule::horizontal(1).style(hairline(p)));
    }

    body_col = body_col.push(editor);

    if app.editor_problems_open && !diags.is_empty() {
        let mut diag_list = column![].spacing(4);
        for d in diags.iter().take(25) {
            let sev_color = match d.severity {
                DiagSeverity::Error => p.minus,
                DiagSeverity::Warning => p.accent,
                DiagSeverity::Info | DiagSeverity::Hint => p.plan_text,
            };
            diag_list = diag_list.push(
                container(
                    row![
                        icon(Icon::AlertTriangle, 12.0, sev_color),
                        text(format!("{}:{}", d.line, d.col))
                            .size(10.5)
                            .font(MONO)
                            .color(p.muted),
                        text(&d.message).size(11.0).color(p.text).width(Length::Fill),
                        button(text("Corrigir").size(10.5))
                            .padding([2, 8])
                            .style(secondary_btn(p))
                            .on_press(Message::FixDiagnosticWithAgent(
                                active_tab.path.clone(),
                                d.clone(),
                            )),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([5, 8])
                .width(Length::Fill)
                .style(boxed(p.panel, p.hairline, 6.0)),
            );
        }

        if diags.len() > 25 {
            diag_list = diag_list.push(
                container(
                    text(format!("Mostrando 25 de {} diagnósticos", diags.len()))
                        .size(10.5)
                        .color(p.muted),
                )
                .padding([4, 8]),
            );
        }

        let problems_hdr = row![
            text(format!("PROBLEMAS ({})", diags.len()))
                .size(10.5)
                .font(MEDIUM)
                .color(p.muted),
            horizontal_space(),
            button(icon(Icon::Close, 11.0, p.muted))
                .padding([2, 4])
                .style(icon_btn(p))
                .on_press(Message::ToggleEditorProblems),
        ]
        .align_y(Alignment::Center);

        body_col = body_col
            .push(rule::Rule::horizontal(1).style(hairline(p)))
            .push(
                container(
                    column![
                        problems_hdr,
                        scrollable(diag_list).height(130).style(thin_scroll(p)),
                    ]
                    .spacing(6),
                )
                .padding([8, 10])
                .width(Length::Fill)
                .style(fill(p.surface)),
            );
    }

    body_col = body_col
        .push(rule::Rule::horizontal(1).style(hairline(p)))
        .push(meta_bar);

    body_col.into()
}

fn editor_style(p: Palette) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    move |_, _| text_editor::Style {
        background: p.bg.into(),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 0.0.into(),
        },
        icon: p.muted,
        placeholder: p.muted,
        value: p.text,
        selection: Color { a: 0.30, ..p.accent },
    }
}

fn breadcrumb_segments(rel_path: &str) -> Vec<String> {
    let normalized = rel_path.replace('\\', "/");
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if parts.is_empty() {
        return vec![rel_path.to_string()];
    }
    if parts.len() <= 4 {
        return parts.into_iter().map(str::to_string).collect();
    }
    vec![
        parts[0].to_string(),
        "...".to_string(),
        parts[parts.len() - 2].to_string(),
        parts[parts.len() - 1].to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_clean_breadcrumb_segments_for_short_deep_and_windows_paths() {
        assert_eq!(breadcrumb_segments("Cargo.toml"), vec!["Cargo.toml"]);
        assert_eq!(
            breadcrumb_segments("src/ui/editor.rs"),
            vec!["src", "ui", "editor.rs"]
        );
        assert_eq!(
            breadcrumb_segments(r"src\ui\editor.rs"),
            vec!["src", "ui", "editor.rs"]
        );
        assert_eq!(
            breadcrumb_segments("pasta_raiz/sub1/sub2/diretorio_ção/arquivo_final.rs"),
            vec!["pasta_raiz", "...", "diretorio_ção", "arquivo_final.rs"]
        );
    }
}
