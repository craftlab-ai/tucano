use iced::widget::{
    button, column, container, horizontal_space, row, rule, scrollable, text, text_input,
};
use iced::{Alignment, Element, Length, Padding};

use crate::model::{badge_for, human_size, DiffKind, PanelTab, Review};
use crate::state::{Message, TucanoApp};
use crate::theme::{
    bare_input, boxed, chip, fill, hairline, icon_btn, primary_btn, row_btn, search_input,
    secondary_btn, tab_btn, thin_scroll, Palette, MEDIUM, MONO, SEMIBOLD,
};
use crate::ui::icons::{icon, icon_box, Icon, SIZE_SM, SIZE_XS};
use crate::ui::inline_prose;

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let mut tabs = row![].spacing(2).align_y(Alignment::Center);
    for tab in PanelTab::ALL {
        tabs = tabs.push(
            button(
                text(tab.label())
                    .size(11.5)
                    .font(MEDIUM)
                    .wrapping(text::Wrapping::None),
            )
            .padding([5, 7])
            .style(tab_btn(p, app.panel_tab == tab))
            .on_press(Message::SelectTab(tab)),
        );
    }

    let tabs_strip = scrollable(tabs)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(2),
        ))
        .width(Length::Fill)
        .style(thin_scroll(p));

    let header = container(
        row![
            tabs_strip,
            button(icon_box(Icon::Close, SIZE_SM, 24.0, p.muted))
                .padding([5, 6])
                .style(icon_btn(p))
                .on_press(Message::TogglePanel),
        ]
        .spacing(4)
        .width(Length::Fill)
        .align_y(Alignment::Center),
    )
    .height(40)
    .padding([0, 8])
    .align_y(Alignment::Center);

    let body: Element<'a, Message> = match app.panel_tab {
        PanelTab::Summary => summary_view(app, p),
        PanelTab::Editor => crate::ui::editor::view(app, p),
        PanelTab::Review => review_view(app, p),
        PanelTab::Browser => browser_view(app, p),
        PanelTab::Terminal => terminal_view(app, p),
        PanelTab::Files => files_view(app, p),
    };

    container(
        column![header, rule::Rule::horizontal(1).style(hairline(p)), body]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(fill(p.panel))
    .into()
}

fn summary_view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let Some(conv) = app.active_conversation() else {
        return empty("Nenhuma conversa ativa.", p);
    };

    let art = conv
        .active_artifact
        .and_then(|id| conv.artifacts.iter().find(|a| a.id == id))
        .or_else(|| conv.artifacts.last());

    let Some(art) = art else {
        return empty(
            "Envie uma solicitação ou clique em 'Inspecionar workspace' para gerar um resumo real.",
            p,
        );
    };

    let file_strip = container(
        row![
            icon(Icon::FileText, SIZE_SM, p.muted),
            text(&art.file_name).size(12).font(MONO).color(p.muted),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding([8, 16])
    .width(Length::Fill);

    let mut content = column![
        text(&art.title).size(18).font(SEMIBOLD).color(p.text),
        inline_prose(&art.summary, p, 13.0),
    ]
    .spacing(10);

    for sec in &art.sections {
        content = content.push(container(
            text(&sec.heading).size(11).font(MEDIUM).color(p.muted),
        ).padding(Padding {
            top: 8.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }));

        for item in &sec.items {
            let item_card = container(
                row![
                    container(text(&item.badge).size(10).font(MONO).color(p.badge_text))
                        .padding([2, 6])
                        .style(chip(p.badge_bg, 4.0)),
                    text(&item.path).size(12.5).font(MONO).color(p.text),
                    horizontal_space(),
                    text(&item.note).size(12).color(p.muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(boxed(p.surface, p.border, 8.0));

            content = content.push(item_card);
        }
    }

    if let Some(v) = &art.verification {
        let (ver_fg, ver_bg, ver_border, ver_icon) = if v.ok {
            (p.ok, p.ok_bg, p.ok_border, Icon::Check)
        } else {
            (p.minus, p.minus_bg, p.minus_border, Icon::AlertTriangle)
        };
        let ver_card = container(
            row![
                icon(ver_icon, SIZE_SM, ver_fg),
                column![
                    text(&v.title).size(13).font(MEDIUM).color(ver_fg),
                    text(&v.detail).size(12).color(p.text_2),
                ]
                .spacing(2),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([11, 14])
        .style(boxed(ver_bg, ver_border, 10.0));

        content = content.push(container(ver_card).padding(Padding {
            top: 8.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }));
    }

    column![
        file_strip,
        rule::Rule::horizontal(1).style(hairline(p)),
        scrollable(content.padding(16))
            .height(Length::Fill)
            .style(thin_scroll(p)),
    ]
    .height(Length::Fill)
    .into()
}

fn review_view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let refresh = button(text("Atualizar").size(11.5))
        .padding([4, 9])
        .style(secondary_btn(p))
        .on_press(Message::RefreshReview);

    let mut header_row = row![
        text("Alterações Git").size(13).font(MEDIUM).color(p.text),
        horizontal_space(),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !app.diff_comments.is_empty() {
        header_row = header_row.push(
            button(
                row![
                    icon(Icon::Send, SIZE_XS, p.on_accent),
                    text(format!("Enviar comentários ({})", app.diff_comments.len())).size(11.0),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([4, 9])
            .style(primary_btn(p))
            .on_press(Message::SendDiffCommentsToAgent),
        );
    }
    if app
        .active_conversation()
        .is_some_and(|c| c.worktree_branch.is_some())
    {
        header_row = header_row
            .push(
                button(
                    row![
                        icon(Icon::GitMerge, SIZE_XS, p.text),
                        text("Criar PR").size(11.0),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .style(secondary_btn(p))
                .on_press(Message::GitCreatePr),
            )
            .push(
                button(
                    row![
                        icon(Icon::AlertTriangle, SIZE_XS, p.text),
                        text("CI").size(11.0),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .style(secondary_btn(p))
                .on_press(Message::GitCheckCi),
            );
    }
    header_row = header_row
        .push(
            button(text(if app.git_history_open { "Fechar histórico" } else { "Histórico" }).size(11.5))
                .padding([4, 9])
                .style(secondary_btn(p))
                .on_press(Message::ToggleGitHistory),
        )
        .push(refresh);

    let mut top_col = column![container(header_row).padding([10, 12])].spacing(0);

    if app.git_history_open {
        let mut hist_col = column![
            text("Histórico recente (git log)").size(11.5).font(MEDIUM).color(p.badge_text),
        ]
        .spacing(4);

        if app.git_history.is_empty() {
            hist_col = hist_col.push(
                text("Nenhum commit encontrado neste repositório.").size(11).color(p.muted),
            );
        } else {
            for c in &app.git_history {
                let is_sel = app.git_commit_diff.as_ref().is_some_and(|(h, _)| h == &c.hash);
                hist_col = hist_col.push(
                    button(
                        row![
                            text(&c.hash).size(10.5).font(MONO).color(p.accent),
                            text(&c.subject).size(11).color(p.text).width(Length::Fill),
                            text(&c.relative_date).size(10).color(p.muted),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 6])
                    .style(tab_btn(p, is_sel))
                    .on_press(Message::InspectGitCommit(c.hash.clone())),
                );
            }
        }

        if let Some((hash, diff_text)) = &app.git_commit_diff {
            let preview: String = diff_text.chars().take(6000).collect();
            hist_col = hist_col.push(
                container(
                    column![
                        row![
                            text(format!("Diff do commit {}", hash)).size(11).font(SEMIBOLD).color(p.text),
                            horizontal_space(),
                            button(text("Fechar diff").size(10.5))
                                .padding([2, 7])
                                .style(secondary_btn(p))
                                .on_press(Message::CloseGitCommitDiff),
                        ]
                        .align_y(Alignment::Center),
                        scrollable(text(preview).size(10.5).font(MONO).color(p.text_2))
                            .height(Length::Fixed(220.0))
                            .style(thin_scroll(p)),
                    ]
                    .spacing(6),
                )
                .padding(8)
                .width(Length::Fill)
                .style(boxed(p.bg, p.border, 8.0)),
            );
        }

        top_col = top_col
            .push(rule::Rule::horizontal(1).style(hairline(p)))
            .push(
                container(scrollable(hist_col).height(Length::Shrink).style(thin_scroll(p)))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .style(fill(p.surface)),
            );
    }

    if matches!(app.review, Review::Changes(_)) {
        let commit_bar = container(
            row![
                text_input("Mensagem de commit...", &app.commit_message)
                    .on_input(Message::CommitMessageChanged)
                    .on_submit(Message::GitCommit)
                    .padding([5, 8])
                    .size(11.5)
                    .style(bare_input(p)),
                button(
                    row![
                        icon(Icon::Sparkle, SIZE_XS, p.accent),
                        text("IA").size(11.0),
                    ]
                    .spacing(3)
                    .align_y(Alignment::Center),
                )
                .padding([4, 8])
                .style(secondary_btn(p))
                .on_press(Message::DraftCommitWithAgent),
                button(text("Commit").size(11.5))
                    .padding([4, 10])
                    .style(primary_btn(p))
                    .on_press(Message::GitCommit),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .width(Length::Fill)
        .style(fill(p.surface));
        top_col = top_col
            .push(rule::Rule::horizontal(1).style(hairline(p)))
            .push(commit_bar);
    }

    if let Some(notice) = &app.git_action_notice {
        let is_err = notice.starts_with("Erro") || notice.starts_with("Falha");
        top_col = top_col.push(
            container(
                text(notice)
                    .size(11.0)
                    .color(if is_err { p.minus } else { p.ok }),
            )
            .padding([4, 12])
            .width(Length::Fill)
            .style(fill(if is_err { p.del_bg } else { p.ok_bg })),
        );
    }

    let body: Element<'a, Message> = match &app.review {
        Review::Loading => empty("Lendo git status / diff...", p),
        Review::NotRepo => empty("Esta pasta não é um repositório Git.", p),
        Review::Clean => empty("Nenhuma alteração pendente no working tree.", p),
        Review::Failed(err) => empty_owned(format!("Erro: {}", err), p),
        Review::Changes(files) => {
            let mut list = column![].spacing(12).padding(Padding {
                top: 8.0,
                right: 12.0,
                bottom: 16.0,
                left: 12.0,
            });

            for file in files {
                let badge = badge_for(std::path::Path::new(&file.path), false);
                let status_bg = if file.staged {
                    p.ok_bg
                } else if file.untracked {
                    p.plan_bg
                } else {
                    p.badge_bg
                };
                let status_fg = if file.staged {
                    p.ok
                } else if file.untracked {
                    p.plan_text
                } else {
                    p.badge_text
                };

                let mut action_row = row![].spacing(4).align_y(Alignment::Center);
                if file.staged {
                    action_row = action_row.push(
                        button(text("Unstage").size(10.5))
                            .padding([2, 6])
                            .style(secondary_btn(p))
                            .on_press(Message::GitUnstageFile(file.path.clone())),
                    );
                } else {
                    action_row = action_row.push(
                        button(
                            row![
                                icon(Icon::CheckSquare, SIZE_XS, p.text),
                                text("Stage").size(10.5),
                            ]
                            .spacing(3)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 6])
                        .style(secondary_btn(p))
                        .on_press(Message::GitStageFile(file.path.clone())),
                    );
                }

                let asking_discard = app
                    .confirm_discard_file
                    .as_ref()
                    .is_some_and(|(f, _)| f == &file.path);
                if asking_discard {
                    let is_untracked = app
                        .confirm_discard_file
                        .as_ref()
                        .is_some_and(|(_, u)| *u);
                    action_row = action_row
                        .push(
                            button(text("Confirmar").size(10.5).color(p.minus))
                                .padding([2, 6])
                                .style(secondary_btn(p))
                                .on_press(Message::GitConfirmDiscardFile(
                                    file.path.clone(),
                                    is_untracked,
                                )),
                        )
                        .push(
                            button(text("Não").size(10.5))
                                .padding([2, 6])
                                .style(secondary_btn(p))
                                .on_press(Message::GitCancelDiscard),
                        );
                } else if !file.staged {
                    action_row = action_row.push(
                        button(icon_box(Icon::Trash, SIZE_XS, 20.0, p.muted))
                            .padding([3, 5])
                            .style(icon_btn(p))
                            .on_press(Message::GitAskDiscardFile(file.path.clone())),
                    );
                }

                let file_hdr = container(
                    column![
                        row![
                            container(text(badge).size(9.5).font(MONO).color(p.badge_text))
                                .padding([1, 5])
                                .style(chip(p.badge_bg, 4.0)),
                            container(text(&file.status_code).size(9.5).font(MONO).color(status_fg))
                                .padding([1, 5])
                                .style(chip(status_bg, 4.0)),
                            text(&file.path).size(11.5).font(MONO).color(p.text),
                            horizontal_space(),
                            text(format!("+{}", file.added))
                                .size(11.0)
                                .font(MONO)
                                .color(p.plus),
                            text(format!("-{}", file.removed))
                                .size(11.0)
                                .font(MONO)
                                .color(p.minus),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                        row![horizontal_space(), action_row].align_y(Alignment::Center),
                    ]
                    .spacing(4),
                )
                .padding([7, 9])
                .width(Length::Fill)
                .style(fill(p.surface));

                let mut lines_col = column![].spacing(0);
                for line in file.lines.iter().take(250) {
                    let (bg, fg, sign) = match line.kind {
                        DiffKind::Hunk => (p.hover, p.plan_text, ""),
                        DiffKind::Added => (p.add_bg, p.plus, "+"),
                        DiffKind::Removed => (p.del_bg, p.minus, "-"),
                        DiffKind::Context => (p.panel, p.text_2, " "),
                    };
                    let no = line
                        .number
                        .map(|n| format!("{:>4}", n))
                        .unwrap_or_else(|| "    ".into());

                    let line_btn = button(
                        row![
                            text(no).size(10.5).font(MONO).color(p.muted),
                            text(sign).size(11.0).font(MONO).color(fg),
                            text(&line.text)
                                .size(11.0)
                                .font(MONO)
                                .color(fg)
                                .width(Length::Fill),
                            icon(Icon::MessageSquare, SIZE_XS, p.muted),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([2, 7])
                    .width(Length::Fill)
                    .style(move |_, s| {
                        let hover_bg = if matches!(s, button::Status::Hovered) {
                            p.hover
                        } else {
                            bg
                        };
                        button::Style {
                            background: Some(hover_bg.into()),
                            border: iced::Border::default(),
                            text_color: fg,
                            ..Default::default()
                        }
                    })
                    .on_press(Message::OpenDiffComment {
                        file: file.path.clone(),
                        line: line.number,
                        snippet: line.text.clone(),
                    });

                    lines_col = lines_col.push(line_btn);

                    // Existing saved comments for this line
                    for c in app
                        .diff_comments
                        .iter()
                        .filter(|c| c.file == file.path && c.line == line.number)
                    {
                        lines_col = lines_col.push(
                            container(
                                row![
                                    icon(Icon::MessageSquare, SIZE_XS, p.accent),
                                    text(&c.body).size(11.0).color(p.text).width(Length::Fill),
                                    button(icon_box(Icon::Close, SIZE_XS, 18.0, p.muted))
                                        .padding([2, 4])
                                        .style(icon_btn(p))
                                        .on_press(Message::DeleteDiffComment(c.id)),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([4, 10])
                            .width(Length::Fill)
                            .style(boxed(p.surface, p.accent, 6.0)),
                        );
                    }

                    // Active inline comment draft box
                    let is_draft_here = app
                        .active_comment_target
                        .as_ref()
                        .is_some_and(|(f, l, _)| f == &file.path && *l == line.number);
                    if is_draft_here {
                        lines_col = lines_col.push(
                            container(
                                row![
                                    text_input("Comentar nesta linha...", &app.active_comment_draft)
                                        .on_input(Message::DiffCommentDraftChanged)
                                        .on_submit(Message::SaveDiffComment)
                                        .padding([4, 7])
                                        .size(11.0)
                                        .style(bare_input(p)),
                                    button(text("Salvar").size(10.5))
                                        .padding([3, 8])
                                        .style(primary_btn(p))
                                        .on_press(Message::SaveDiffComment),
                                    button(text("Cancelar").size(10.5))
                                        .padding([3, 8])
                                        .style(secondary_btn(p))
                                        .on_press(Message::CancelDiffComment),
                                ]
                                .spacing(5)
                                .align_y(Alignment::Center),
                            )
                            .padding([5, 8])
                            .width(Length::Fill)
                            .style(boxed(p.surface, p.border, 6.0)),
                        );
                    }
                }

                if file.lines.len() > 250 {
                    lines_col = lines_col.push(
                        container(
                            text(format!(
                                "... +{} linhas omitidas",
                                file.lines.len() - 250
                            ))
                            .size(10.5)
                            .font(MONO)
                            .color(p.muted),
                        )
                        .padding([4, 8])
                        .width(Length::Fill)
                        .style(fill(p.surface)),
                    );
                }

                list = list.push(
                    container(
                        column![file_hdr, rule::Rule::horizontal(1).style(hairline(p)), lines_col],
                    )
                    .width(Length::Fill)
                    .style(boxed(p.panel, p.border, 10.0)),
                );
            }

            scrollable(list)
                .height(Length::Fill)
                .style(thin_scroll(p))
                .into()
        }
    };

    column![top_col, rule::Rule::horizontal(1).style(hairline(p)), body]
        .height(Length::Fill)
        .into()
}

fn ansi_to_color(c: crate::pty::AnsiColor, p: Palette) -> iced::Color {
    use crate::pty::AnsiColor;
    match c {
        AnsiColor::Default => p.text,
        AnsiColor::Black | AnsiColor::BrightBlack => p.muted,
        AnsiColor::Red | AnsiColor::BrightRed => p.minus,
        AnsiColor::Green | AnsiColor::BrightGreen => p.ok,
        AnsiColor::Yellow | AnsiColor::BrightYellow => p.accent,
        AnsiColor::Blue | AnsiColor::BrightBlue | AnsiColor::Cyan | AnsiColor::BrightCyan => {
            p.plan_text
        }
        AnsiColor::Magenta | AnsiColor::BrightMagenta => p.badge_text,
        AnsiColor::White | AnsiColor::BrightWhite => p.text,
    }
}

fn terminal_view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let cwd = app.active_cwd().display().to_string();
    let pty_key = app.active_pty_key();
    let tabs = app.terminal_tabs_for_active_cwd();

    let mut tab_row = row![].spacing(4).align_y(Alignment::Center);
    if tabs.is_empty() {
        tab_row = tab_row.push(
            container(text("Terminal 1").size(10.5).font(MEDIUM).color(p.text))
                .padding([3, 8])
                .style(chip(p.surface, 5.0)),
        );
    } else {
        for tab in &tabs {
            let is_active = tab.pty_key == pty_key;
            let mut item = row![
                button(
                    text(&tab.title)
                        .size(10.5)
                        .font(if is_active { MEDIUM } else { iced::Font::DEFAULT })
                        .color(if is_active { p.text } else { p.text_2 }),
                )
                .padding([3, 8])
                .style(tab_btn(p, is_active))
                .on_press(Message::SelectTerminalTab(tab.id)),
            ]
            .spacing(1)
            .align_y(Alignment::Center);

            if tabs.len() > 1 {
                item = item.push(
                    button(icon_box(Icon::Close, SIZE_XS, 18.0, p.muted))
                        .padding([3, 4])
                        .style(icon_btn(p))
                        .on_press(Message::CloseTerminalTab(tab.id)),
                );
            }
            tab_row = tab_row.push(item);
        }
    }
    tab_row = tab_row.push(
        button(icon_box(Icon::Plus, SIZE_XS, 22.0, p.text))
            .padding([3, 6])
            .style(secondary_btn(p))
            .on_press(Message::NewTerminalTab),
    );

    let top = container(
        column![
            tab_row,
            row![
                text(cwd).size(10.5).font(MONO).color(p.muted),
                horizontal_space(),
                button(text("Ctrl+C").size(10.5).font(MONO))
                    .padding([3, 7])
                    .style(secondary_btn(p))
                    .on_press(Message::PtySendCtrlC),
                button(text("Reiniciar").size(10.5))
                    .padding([3, 7])
                    .style(secondary_btn(p))
                    .on_press(Message::PtyRestart),
                button(text("Limpar").size(10.5))
                    .padding([3, 7])
                    .style(secondary_btn(p))
                    .on_press(Message::ClearTerminal),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        ]
        .spacing(6),
    )
    .padding([8, 10]);

    let mut lines_col = column![].spacing(1).padding([8, 10]);
    if let Some(err) = &app.pty_notice {
        lines_col = lines_col.push(text(err).size(11.5).font(MONO).color(p.minus));
    }

    if let Some(buf) = app.pty_buffers.get(&pty_key).filter(|b| b.has_output()) {
        let cur_line = buf.cur_line_preview();
        let tail_limit = if cur_line.is_some() { 299 } else { 300 };
        let committed = buf.tail_lines(tail_limit);
        for line in committed.into_iter().chain(cur_line.as_ref()) {
            let mut spans: Vec<iced::widget::text::Span<'_, Message, iced::Font>> = Vec::new();
            for sp in &line.spans {
                let s = iced::widget::span(sp.text.clone())
                    .font(MONO)
                    .color(ansi_to_color(sp.style.fg, p));
                spans.push(s);
            }
            if spans.is_empty() {
                lines_col = lines_col.push(text(" ").size(11.0).font(MONO));
            } else {
                lines_col = lines_col.push(iced::widget::rich_text(spans).size(11.5));
            }
        }
    } else if app.pty_spawned.contains(&pty_key) {
        lines_col = lines_col.push(
            text("Sessão PowerShell pronta. Digite um comando abaixo.")
                .size(11.5)
                .font(MONO)
                .color(p.muted),
        );
    } else {
        lines_col = lines_col.push(
            text("Iniciando sessão interativa PowerShell (ConPTY)...")
                .size(11.5)
                .font(MONO)
                .color(p.muted),
        );
    }

    let hist_controls = row![
        button(icon_box(Icon::ArrowUp, SIZE_XS, 22.0, p.muted))
            .padding([4, 5])
            .style(icon_btn(p))
            .on_press(Message::TerminalHistoryPrev),
        button(icon_box(Icon::ArrowDown, SIZE_XS, 22.0, p.muted))
            .padding([4, 5])
            .style(icon_btn(p))
            .on_press(Message::TerminalHistoryNext),
    ]
    .spacing(2)
    .align_y(Alignment::Center);

    let prompt_bar = container(
        row![
            text(">").size(13).font(MONO).color(p.accent),
            text_input("Digite um comando para o PTY...", &app.term_input)
                .on_input(Message::TermInputChanged)
                .on_submit(Message::RunTermCommand)
                .padding([5, 6])
                .size(12.0)
                .font(MONO)
                .style(bare_input(p)),
            hist_controls,
            button(text("Enviar").size(11.5))
                .padding([5, 10])
                .style(primary_btn(p))
                .on_press(Message::RunTermCommand),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .padding([7, 10])
    .style(boxed(p.surface, p.border, 10.0));

    column![
        top,
        rule::Rule::horizontal(1).style(hairline(p)),
        container(
            scrollable(lines_col)
                .height(Length::Fill)
                .width(Length::Fill)
                .style(thin_scroll(p)),
        )
        .height(Length::Fill)
        .width(Length::Fill)
        .style(fill(p.bg)),
        container(prompt_bar).padding(10),
    ]
    .height(Length::Fill)
    .into()
}

fn browser_view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let preview_label = if app.browser_loading {
        "Capturando..."
    } else {
        "Preview"
    };

    let mut bar_row = row![
        text_input("http://localhost:3000 ou https://...", &app.browser_url)
            .on_input(Message::BrowserUrlChanged)
            .on_submit(Message::CaptureBrowserPreview)
            .padding([5, 8])
            .size(12)
            .font(MONO)
            .style(bare_input(p)),
        button(text(preview_label).size(11.5))
            .padding([5, 10])
            .style(primary_btn(p))
            .on_press_maybe((!app.browser_loading).then_some(Message::CaptureBrowserPreview)),
        button(text("Externo").size(11.5))
            .padding([5, 9])
            .style(secondary_btn(p))
            .on_press(Message::OpenExternalUrl),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if app.browser_preview_png.is_some() {
        bar_row = bar_row.push(
            button(
                row![
                    icon(Icon::Image, SIZE_XS, p.text),
                    text("Enviar ao chat").size(11.5),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 9])
            .style(secondary_btn(p))
            .on_press(Message::AttachBrowserPreviewToChat),
        );
    }

    let url_bar = container(bar_row)
        .padding([6, 10])
        .style(boxed(p.surface, p.border, 10.0));

    let mut vp_row = row![
        text("Viewport:").size(10.5).color(p.muted),
        button(text("Desktop").size(10.5))
            .padding([3, 8])
            .style(tab_btn(
                p,
                app.browser_viewport == crate::browser::BrowserViewport::Desktop,
            ))
            .on_press(Message::SetBrowserViewport(
                crate::browser::BrowserViewport::Desktop,
            )),
        button(text("Mobile").size(10.5))
            .padding([3, 8])
            .style(tab_btn(
                p,
                app.browser_viewport == crate::browser::BrowserViewport::Mobile,
            ))
            .on_press(Message::SetBrowserViewport(
                crate::browser::BrowserViewport::Mobile,
            )),
        button(
            text(if app.browser_inspect_mode {
                "Inspecionar: ON"
            } else {
                "Inspecionar"
            })
            .size(10.5),
        )
        .padding([3, 8])
        .style(tab_btn(p, app.browser_inspect_mode))
        .on_press_maybe(
            app.browser_preview_handle
                .is_some()
                .then_some(Message::ToggleBrowserInspectMode),
        ),
    ]
    .spacing(5)
    .align_y(Alignment::Center);
    if let Some(suggested) = app.suggest_browser_url() {
        if suggested != app.browser_url {
            vp_row = vp_row.push(horizontal_space()).push(
                button(text("Usar projeto").size(10.5).color(p.badge_text))
                    .padding([3, 8])
                    .style(secondary_btn(p))
                    .on_press(Message::SelectBrowserHistory(suggested)),
            );
        }
    }

    let mut content_col = column![url_bar, vp_row].spacing(8);

    if !app.browser_history.is_empty() {
        let mut hist_row = row![text("Recentes:").size(10.5).color(p.muted)]
            .spacing(5)
            .align_y(Alignment::Center);
        for url in app.browser_history.iter().take(4) {
            let short: String = url
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .chars()
                .take(22)
                .collect();
            hist_row = hist_row.push(
                button(text(short).size(10.5).font(MONO).color(p.text_2))
                    .padding([2, 7])
                    .style(secondary_btn(p))
                    .on_press(Message::SelectBrowserHistory(url.clone())),
            );
        }
        content_col = content_col.push(hist_row);
    }

    if let Some(err) = &app.browser_error {
        content_col = content_col.push(
            container(text(err).size(11.5).color(p.minus))
                .padding(10)
                .width(Length::Fill)
                .style(boxed(p.del_bg, p.border, 8.0)),
        );
    }

    if let Some(el) = &app.browser_picked_element {
        let styles_preview: String = el
            .computed_styles
            .iter()
            .take(4)
            .map(|(k, v)| format!("{}: {}", k, v))
            .collect::<Vec<_>>()
            .join(" · ");
        let picked_card = container(
            column![
                row![
                    text(format!("<{}> {}", el.tag, el.selector))
                        .size(11.0)
                        .font(MONO)
                        .color(p.accent),
                    horizontal_space(),
                    text(format!("{}x{}", el.rect.2, el.rect.3))
                        .size(10.0)
                        .font(MONO)
                        .color(p.muted),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                text(if styles_preview.is_empty() {
                    el.text_preview.clone()
                } else {
                    styles_preview
                })
                .size(10.5)
                .color(p.text_2),
                row![
                    button(
                        row![
                            icon(Icon::Send, SIZE_XS, p.on_accent),
                            text("Enviar elemento ao chat").size(11.0),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .padding([4, 9])
                    .style(primary_btn(p))
                    .on_press(Message::AttachPickedElementToChat),
                    button(text("Limpar").size(10.5))
                        .padding([4, 8])
                        .style(secondary_btn(p))
                        .on_press(Message::ClearPickedElement),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ]
            .spacing(5),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .style(boxed(p.surface, p.accent, 8.0));
        content_col = content_col.push(picked_card);
    }

    if let Some(handle) = &app.browser_preview_handle {
        let cap_url = app.browser_preview_url.as_deref().unwrap_or(&app.browser_url);
        let hint = if app.browser_inspect_mode {
            "Modo Inspecionar ativo — clique em qualquer elemento do preview para capturar DOM + CSS"
        } else {
            ""
        };
        let preview_img: Element<'a, Message> = {
            let img = iced::widget::image(handle.clone())
                .width(Length::Fill)
                .content_fit(iced::ContentFit::Contain);
            if app.browser_inspect_mode {
                Element::new(PreviewClickBox::new(img.into(), |rx, ry| {
                    Message::InspectBrowserPoint(rx, ry)
                }))
            } else {
                img.into()
            }
        };
        let mut card_col = column![
            text(format!(
                "Preview {} — {}",
                app.browser_preview_viewport.label(),
                cap_url
            ))
            .size(10.5)
            .font(MONO)
            .color(p.muted),
        ]
        .spacing(6);
        if !hint.is_empty() {
            card_col = card_col.push(text(hint).size(10.5).color(p.accent));
        }
        card_col = card_col.push(
            scrollable(preview_img)
                .height(Length::Fill)
                .style(thin_scroll(p)),
        );
        let preview_card = container(card_col)
            .padding(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0));
        content_col = content_col.push(preview_card);
    } else {
        content_col = content_col.push(
            container(
                column![
                    text("Preview visual integrado (Edge/Chrome headless)")
                        .size(13.5)
                        .font(MEDIUM)
                        .color(p.text),
                    text("Digite uma URL local (ex.: localhost:3000) ou externa e clique em 'Preview' para capturar a tela dentro do Tucano e enviar o print direto ao agente.")
                        .size(12)
                        .color(p.muted),
                ]
                .spacing(6),
            )
            .padding(14)
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0)),
        );
    }

    container(content_col.padding(12))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn files_view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let proj_name = app
        .active_project()
        .map(|pr| pr.name.as_str())
        .unwrap_or("Projeto");
    let proj_root = app.active_cwd().display().to_string();

    let mut hdr_col = column![
        text(proj_root).size(10.5).font(MONO).color(p.muted),
        row![
            text(format!("{} · {} itens", proj_name, app.tree_rows.len()))
                .size(12)
                .color(p.text_2),
            horizontal_space(),
            button(
                row![
                    icon(Icon::Search, SIZE_XS, if app.text_search_open { p.accent } else { p.muted }),
                    text("Buscar").size(11),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 7])
            .style({
                let active = app.text_search_open;
                move |t, s| {
                    if active {
                        tab_btn(p, true)(t, s)
                    } else {
                        secondary_btn(p)(t, s)
                    }
                }
            })
            .on_press(Message::ToggleTextSearch),
            button(icon_box(Icon::Refresh, SIZE_XS, 22.0, p.muted))
                .padding([4, 6])
                .style(secondary_btn(p))
                .on_press(Message::RefreshFiles),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    ]
    .spacing(6);

    if app.text_search_open {
        let search_box = text_input("Buscar texto no projeto (Ctrl+Shift+F)...", &app.text_search_query)
            .on_input(Message::TextSearchChanged)
            .padding([5, 9])
            .size(12)
            .style(search_input(p));
        hdr_col = hdr_col.push(search_box);
    }

    let header = container(hdr_col).padding([9, 12]);

    let body: Element<'a, Message> = if app.text_search_open && !app.text_search_query.trim().is_empty() {
        let mut results = column![].spacing(3).padding([6, 8]);
        if app.text_search_results.is_empty() {
            results = results.push(
                container(
                    text("Nenhuma ocorrência encontrada.")
                        .size(12)
                        .color(p.muted),
                )
                .padding(14),
            );
        } else {
            results = results.push(
                container(
                    text(format!("{} resultados", app.text_search_results.len()))
                        .size(11)
                        .color(p.muted),
                )
                .padding([2, 6]),
            );
            for m in &app.text_search_results {
                let item = button(
                    column![
                        row![
                            text(&m.rel_path).size(11.5).font(MONO).color(p.accent),
                            text(format!(":{}", m.line_no))
                                .size(11)
                                .font(MONO)
                                .color(p.plan_text),
                        ]
                        .spacing(2),
                        text(&m.line_text).size(11).font(MONO).color(p.text_2),
                    ]
                    .spacing(2),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(row_btn(p, false))
                .on_press(Message::OpenSearchMatch(m.path.clone(), m.line_no));
                results = results.push(item);
            }
        }
        scrollable(results)
            .height(Length::Fill)
            .style(thin_scroll(p))
            .into()
    } else {
        let mut list = column![].spacing(1).padding([6, 6]);
        let active_editor_path = app
            .active_editor_tab
            .and_then(|id| app.editor_tabs.iter().find(|t| t.id == id))
            .map(|t| &t.path);

        for row_item in &app.tree_rows {
            let indent = (row_item.depth as f32) * 14.0;
            let is_selected = active_editor_path == Some(&row_item.path);

            let content = if row_item.is_dir {
                let chev = if row_item.expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                row![
                    icon(chev, SIZE_XS, p.muted),
                    icon(
                        Icon::Folder,
                        SIZE_SM,
                        if row_item.expanded {
                            p.plan_text
                        } else {
                            p.muted
                        },
                    ),
                    text(&row_item.name)
                        .size(12.0)
                        .font(MEDIUM)
                        .color(p.text),
                ]
                .spacing(5)
                .align_y(Alignment::Center)
            } else {
                let badge = badge_for(&row_item.path, false);
                row![
                    container(text(badge).size(9.0).font(MONO).color(p.badge_text))
                        .padding([1, 4])
                        .style(chip(p.badge_bg, 3.0)),
                    text(&row_item.name).size(12.0).color(p.text_2),
                    horizontal_space(),
                    text(human_size(row_item.size))
                        .size(10.5)
                        .font(MONO)
                        .color(p.muted),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            };

            let msg = if row_item.is_dir {
                Message::ToggleTreeDir(row_item.path.clone())
            } else {
                Message::OpenFile(row_item.path.clone())
            };

            let item_btn = button(container(content).padding(Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: indent,
            }))
            .width(Length::Fill)
            .padding([4, 6])
            .style(row_btn(p, is_selected))
            .on_press(msg);

            list = list.push(item_btn);
        }

        if app.tree_rows.is_empty() {
            list = list.push(
                container(text("Pasta vazia.").size(12).color(p.muted)).padding(14),
            );
        }

        scrollable(list)
            .height(Length::Fill)
            .style(thin_scroll(p))
            .into()
    };

    let mut main_col = column![
        header,
        rule::Rule::horizontal(1).style(hairline(p)),
        body,
    ]
    .height(Length::Fill);

    if let Some(notice) = &app.editor_notice {
        if notice.starts_with("Arquivo binário")
            || notice.starts_with("Arquivo muito grande")
            || notice.starts_with("Erro")
        {
            main_col = main_col.push(
                container(text(notice).size(11).color(p.minus))
                    .padding([6, 10])
                    .width(Length::Fill)
                    .style(fill(p.del_bg)),
            );
        }
    }

    main_col.into()
}

fn empty<'a>(msg: &'a str, p: Palette) -> Element<'a, Message> {
    container(text(msg).size(12.5).color(p.muted))
        .padding(24)
        .center(Length::Fill)
        .into()
}

fn empty_owned<'a>(msg: String, p: Palette) -> Element<'a, Message> {
    container(text(msg).size(12.5).color(p.minus))
        .padding(24)
        .center(Length::Fill)
        .into()
}

struct PreviewClickBox<'a, F> {
    content: Element<'a, Message>,
    on_click: F,
}

impl<'a, F> PreviewClickBox<'a, F>
where
    F: Fn(f32, f32) -> Message,
{
    fn new(content: Element<'a, Message>, on_click: F) -> Self {
        Self { content, on_click }
    }
}

impl<F> iced::advanced::Widget<Message, iced::Theme, iced::Renderer> for PreviewClickBox<'_, F>
where
    F: Fn(f32, f32) -> Message,
{
    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn on_event(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        viewport: &iced::Rectangle,
    ) -> iced::event::Status {
        if let iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)) =
            event
        {
            let bounds = layout.bounds();
            if let Some(pos) = cursor.position_in(bounds) {
                if bounds.width > 1.0 && bounds.height > 1.0 {
                    let rx = (pos.x / bounds.width).clamp(0.0, 1.0);
                    let ry = (pos.y / bounds.height).clamp(0.0, 1.0);
                    shell.publish((self.on_click)(rx, ry));
                    return iced::event::Status::Captured;
                }
            }
        }
        self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        )
    }

    fn mouse_interaction(
        &self,
        _tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        _viewport: &iced::Rectangle,
        _renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            iced::mouse::Interaction::Crosshair
        } else {
            iced::mouse::Interaction::default()
        }
    }
}
