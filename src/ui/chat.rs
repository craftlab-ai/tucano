use chrono::{DateTime, Local};
use iced::widget::{
    button, column, container, horizontal_space, image, mouse_area, rich_text, row, rule,
    scrollable, span, stack, text, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};

use crate::acp::{split_recommended_prefix, PendingQuestions};
use crate::agy::effort_label_pt;
use crate::model::{ChatMessage, Conversation, MentionTarget, Mode, PanelTab, Review, Role};
use crate::state::{
    composer_input_id, format_msg_timestamp, parse_slash_segments, preview_queued_prompt,
    prompt_preceding_message, Message, PromptSegment, QuickKind, TucanoApp,
};
use crate::theme::{
    bare_btn, bare_input, boxed, card_btn, chip, composer, hairline, icon_btn, popover_card,
    primary_btn, question_option_btn, question_step_btn, row_btn, search_input, secondary_btn,
    selector_btn, send_btn, stop_btn, tab_btn, thin_scroll, Palette, MEDIUM, MONO, SEMIBOLD,
};
use crate::ui::icons::{icon, Icon};
use crate::ui::markdown;

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let Some(conv) = app.active_conversation() else {
        return container(text("Nenhuma conversa selecionada.").color(p.muted))
            .center(Length::Fill)
            .into();
    };

    let proj_name = app
        .active_project()
        .map(|pr| pr.name.as_str())
        .unwrap_or("Workspace");

    let stream_content: Element<'a, Message> = if conv.messages.is_empty() {
        empty_state(app, proj_name, p)
    } else {
        let now = Local::now();
        let mut items = column![].spacing(20);
        let last_agent_id = conv
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Agent)
            .map(|m| m.id);

        for msg in &conv.messages {
            let show_review_summary = last_agent_id == Some(msg.id);
            items = items.push(view_message(app, conv, msg, show_review_summary, now, p));
        }

        if app.is_active_running() {
            items = items.push(
                row![
                    icon(Icon::Sparkle, 13.0, p.accent),
                    text("Antigravity trabalhando...").size(12.5).color(p.muted),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            );
        }

        scrollable(
            container(container(items).max_width(740).width(Length::Fill))
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding([22, 24]),
        )
        .height(Length::Fill)
        .width(Length::Fill)
        .style(thin_scroll(p))
        .into()
    };

    let mut body_area: Element<'a, Message> = stream_content;
    if app.overview_open {
        body_area = stack![body_area, overview_overlay(app, conv, p)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    if app.model_picker_open {
        body_area = stack![body_area, model_picker_overlay(app, p)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    if app.context_menu_open {
        body_area = stack![body_area, context_menu_overlay(p)]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    let composer_area = composer_box(app, p);

    column![
        container(body_area)
            .width(Length::Fill)
            .height(Length::Fill),
        composer_area,
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn empty_state<'a>(
    _app: &'a TucanoApp,
    proj_name: &'a str,
    p: Palette,
) -> Element<'a, Message> {
    let quick_pills = row![
        button(text("Inspecionar workspace").size(11.5))
            .padding([6, 11])
            .style(secondary_btn(p))
            .on_press(Message::QuickAction(QuickKind::ScanWorkspace)),
        button(text("Ver git diff").size(11.5))
            .padding([6, 11])
            .style(secondary_btn(p))
            .on_press(Message::QuickAction(QuickKind::CheckGit)),
        button(text("Abrir terminal").size(11.5))
            .padding([6, 11])
            .style(secondary_btn(p))
            .on_press(Message::QuickAction(QuickKind::OpenTerminal)),
    ]
    .spacing(8);

    let icon_badge = container(icon(Icon::MessageSquare, 20.0, p.text_2))
        .width(46)
        .height(46)
        .center_x(46)
        .center_y(46)
        .style(boxed(p.surface, p.border, 12.0));

    container(
        column![
            icon_badge,
            text("Inicie um chat com Tucano")
                .size(16)
                .font(SEMIBOLD)
                .color(p.text),
            text(format!(
                "Peça ao agente para inspecionar código, explicar saídas ou alterar {}.",
                proj_name
            ))
            .size(12.5)
            .color(p.muted),
            container(quick_pills).padding(Padding {
                top: 8.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            }),
        ]
        .spacing(10)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center(Length::Fill)
    .into()
}

fn view_message<'a>(
    app: &'a TucanoApp,
    conv: &'a Conversation,
    msg: &'a ChatMessage,
    show_review_summary: bool,
    now: DateTime<Local>,
    p: Palette,
) -> Element<'a, Message> {
    match msg.role {
        Role::User => {
            let mode_chip = container(text(msg.mode.label()).size(11).color(p.plan_text))
                .padding([2, 7])
                .style(chip(p.plan_bg, 5.0));

            let mut bubble_col = column![
                row![mode_chip, user_message_body(&msg.text, p)]
                    .spacing(9)
                    .align_y(Alignment::Start),
            ]
            .spacing(8);

            if !msg.attachments.is_empty() {
                let mut thumbs = row![].spacing(6).align_y(Alignment::Center);
                for att in &msg.attachments {
                    thumbs = thumbs.push(
                        column![
                            image(att.handle.clone()).width(64).height(48),
                            text(&att.name).size(9.5).color(p.muted),
                        ]
                        .spacing(2)
                        .align_x(Alignment::Center),
                    );
                }
                bubble_col = bubble_col.push(thumbs);
            }

            let bubble = container(bubble_col)
                .padding([9, 14])
                .max_width(560)
                .style(boxed(p.surface, p.border, 12.0));

            row![horizontal_space(), bubble]
                .width(Length::Fill)
                .into()
        }
        Role::Agent => {
            let mut col = column![].spacing(10).width(Length::Fill);

            if let Some(work) = &msg.work {
                let arrow = if work.expanded {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                };
                let tok_suffix = work
                    .tokens
                    .map(|t| format!(" · {} tok", t))
                    .unwrap_or_default();
                let trigger = button(
                    row![
                        text(format!(
                            "Trabalhou por {:.2}s · {} {}{}",
                            work.seconds,
                            work.steps.len(),
                            if work.steps.len() == 1 { "etapa" } else { "etapas" },
                            tok_suffix
                        ))
                        .size(12.5)
                        .color(p.muted),
                        icon(arrow, 12.0, p.muted),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([2, 0])
                .style(bare_btn(p))
                .on_press(Message::ToggleWorkLog(msg.id));

                col = col.push(trigger);

                if work.expanded {
                    let mut list = column![].spacing(5);
                    if !work.thought.trim().is_empty() {
                        list = list.push(
                            container(
                                text(work.thought.trim())
                                    .size(12.0)
                                    .color(p.muted),
                            )
                            .padding([4, 8])
                            .width(Length::Fill)
                            .style(boxed(p.surface, p.hairline, 6.0)),
                        );
                    }
                    for step in &work.steps {
                        let mut step_row =
                            row![text(&step.verb).size(12.5).color(p.muted)].spacing(7);

                        if let Some(b) = &step.badge {
                            step_row = step_row.push(
                                container(text(b).size(10).font(MONO).color(p.badge_text))
                                    .padding([1, 5])
                                    .style(chip(p.badge_bg, 4.0)),
                            );
                        }

                        step_row = step_row
                            .push(text(&step.target).size(12.5).font(MONO).color(p.text))
                            .push(text(&step.detail).size(12).color(p.muted));

                        list = list.push(step_row.align_y(Alignment::Center));
                    }

                    let timeline = row![
                        rule::Rule::vertical(1).style(hairline(p)),
                        container(list).padding(Padding {
                            top: 2.0,
                            right: 0.0,
                            bottom: 2.0,
                            left: 12.0,
                        }),
                    ]
                    .height(Length::Shrink);

                    col = col.push(container(timeline).padding(Padding {
                        top: 0.0,
                        right: 0.0,
                        bottom: 4.0,
                        left: 4.0,
                    }));
                }
            }

            if !msg.text.is_empty() {
                col = col.push(markdown::view(&msg.text, msg.id, app.copied_msg_id, p));
            } else if msg.streaming {
                col = col.push(text("...").size(13.5).color(p.muted));
            }

            if let Some(art_id) = msg.artifact_id {
                if let Some(art) = conv.artifacts.iter().find(|a| a.id == art_id) {
                    let art_card = button(
                        column![
                            row![
                                icon(Icon::FileText, 14.0, p.plan_text),
                                text(&art.title).size(13.5).font(MEDIUM).color(p.text),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center),
                            text(&art.summary).size(12.5).color(p.muted),
                        ]
                        .spacing(4),
                    )
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(card_btn(p))
                    .on_press(Message::OpenArtifact(art_id));

                    col = col.push(art_card);
                }
            }

            if show_review_summary {
                if let Review::Changes(files) = &app.review {
                    let add: u32 = files.iter().map(|f| f.added).sum();
                    let del: u32 = files.iter().map(|f| f.removed).sum();

                    let review_row = container(
                        row![
                            text(format!(
                                "{} {} alterados",
                                files.len(),
                                if files.len() == 1 { "arquivo" } else { "arquivos" }
                            ))
                            .size(13)
                            .color(p.text),
                            text(format!("+{}", add)).size(12.5).font(MONO).color(p.plus),
                            text(format!("-{}", del)).size(12.5).font(MONO).color(p.minus),
                            horizontal_space(),
                            button(
                                row![
                                    icon(Icon::PanelRight, 13.0, p.text),
                                    text("Revisão").size(12),
                                ]
                                .spacing(6)
                                .align_y(Alignment::Center),
                            )
                            .padding([5, 11])
                            .style(secondary_btn(p))
                            .on_press(Message::SelectTab(PanelTab::Review)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(boxed(p.surface, p.border, 10.0));

                    col = col.push(review_row);
                }
            }

            let ts_label = format_msg_timestamp(msg.created, now);
            let is_copied = app.copied_msg_id == Some(msg.id);
            let can_resend = !app.is_active_running()
                && !msg.streaming
                && prompt_preceding_message(&conv.messages, msg.id).is_some();

            let copy_btn = button(
                row![
                    icon(
                        if is_copied { Icon::Check } else { Icon::Copy },
                        11.5,
                        if is_copied { p.ok } else { p.muted },
                    ),
                    text(if is_copied { "Copiado" } else { "Copiar" })
                        .size(11.5)
                        .color(if is_copied { p.ok } else { p.muted }),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 7])
            .style(icon_btn(p))
            .on_press(Message::CopyText(msg.id, msg.text.clone()));

            let fork_btn = button(
                row![
                    icon(Icon::Fork, 11.5, p.muted),
                    text("Fork").size(11.5).color(p.muted),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 7])
            .style(icon_btn(p))
            .on_press(Message::ForkConversation);

            let mut resend_btn = button(
                row![
                    icon(
                        Icon::Refresh,
                        11.5,
                        if can_resend { p.muted } else { p.border },
                    ),
                    text("Reenviar")
                        .size(11.5)
                        .color(if can_resend { p.muted } else { p.border }),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([3, 7])
            .style(icon_btn(p));
            if can_resend {
                resend_btn = resend_btn.on_press(Message::ResendPromptForMessage(msg.id));
            }

            let footer = row![
                horizontal_space(),
                text(ts_label).size(11.0).color(p.muted),
                copy_btn,
                fork_btn,
                resend_btn,
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            col = col.push(footer);
            col.into()
        }
    }
}

fn user_message_body<'a>(body: &'a str, p: Palette) -> Element<'a, Message> {
    let pill_bg = Color { a: 0.16, ..p.accent };
    let pill_border = Color { a: 0.45, ..p.accent };

    let mut lines_col = column![].spacing(3);
    let mut had_line = false;

    for raw_line in body.split('\n') {
        let line = raw_line.trim_end_matches('\r');
        had_line = true;
        let segs = parse_slash_segments(line);
        if segs.is_empty() {
            lines_col = lines_col.push(text("").size(13.5));
            continue;
        }
        let mut spans: Vec<iced::widget::text::Span<'a, Message, iced::Font>> = Vec::new();
        for seg in segs {
            match seg {
                PromptSegment::Text(t) => {
                    spans.push(span(t).color(p.text));
                }
                PromptSegment::Command(cmd) => {
                    spans.push(
                        span(cmd)
                            .font(MONO)
                            .color(p.accent)
                            .background(pill_bg)
                            .border(Border {
                                color: pill_border,
                                width: 1.0,
                                radius: 6.0.into(),
                            })
                            .padding([1, 6]),
                    );
                }
            }
        }
        lines_col = lines_col.push(rich_text(spans).size(13.5));
    }

    if !had_line {
        return text("").size(13.5).into();
    }
    lines_col.into()
}

fn overview_overlay<'a>(
    app: &'a TucanoApp,
    conv: &'a Conversation,
    p: Palette,
) -> Element<'a, Message> {
    let diff_stats = match &app.review {
        Review::Changes(files) => {
            let a: u32 = files.iter().map(|f| f.added).sum();
            let d: u32 = files.iter().map(|f| f.removed).sum();
            Some((a, d))
        }
        _ => None,
    };

    let mut card = column![
        text("VISÃO GERAL").size(10.5).font(MEDIUM).color(p.muted),
        button(
            row![
                icon(Icon::FileText, 13.0, p.muted),
                text("Revisão").size(12.5).color(p.text),
                horizontal_space(),
                text(
                    diff_stats
                        .map(|(a, d)| format!("+{} -{}", a, d))
                        .unwrap_or_default()
                )
                .size(11)
                .font(MONO)
                .color(p.muted),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 8])
        .style(row_btn(p, app.panel_open && app.panel_tab == PanelTab::Review))
        .on_press(Message::SelectTab(PanelTab::Review)),
        overview_row(Icon::Folder, "Arquivos", PanelTab::Files, app, p),
        overview_row(Icon::Terminal, "Terminal", PanelTab::Terminal, app, p),
        overview_row(Icon::Globe, "Navegador", PanelTab::Browser, app, p),
        rule::Rule::horizontal(1).style(hairline(p)),
        text("ARTEFATOS").size(10.5).font(MEDIUM).color(p.muted),
    ]
    .spacing(4);

    if conv.artifacts.is_empty() {
        card = card.push(
            container(text("Nenhum artefato ainda").size(12).color(p.muted)).padding([4, 6]),
        );
    } else {
        let mut artifacts_col = column![].spacing(3);
        for art in &conv.artifacts {
            artifacts_col = artifacts_col.push(
                button(
                    row![
                        icon(Icon::FileText, 13.0, p.plan_text),
                        text(&art.title).size(12).color(p.text),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(row_btn(p, conv.active_artifact == Some(art.id)))
                .on_press(Message::OpenArtifact(art.id)),
            );
        }
        card = card.push(
            container(
                scrollable(artifacts_col)
                    .height(Length::Shrink)
                    .style(thin_scroll(p)),
            )
            .max_height(220)
            .width(Length::Fill),
        );
    }

    let modal = mouse_area(
        container(card)
            .width(225)
            .padding(10)
            .style(boxed(p.surface, p.border, 12.0)),
    )
    .on_press(Message::Noop);

    let backdrop = container(modal)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .padding(14);

    mouse_area(backdrop).on_press(Message::PopupEscape).into()
}

fn overview_row<'a>(
    glyph: Icon,
    label: &'a str,
    tab: PanelTab,
    app: &'a TucanoApp,
    p: Palette,
) -> Element<'a, Message> {
    let active = app.panel_open && app.panel_tab == tab;
    button(
        row![
            icon(glyph, 13.0, p.muted),
            text(label).size(12.5).color(p.text),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([6, 8])
    .style(row_btn(p, active))
    .on_press(Message::SelectTab(tab))
    .into()
}

fn model_picker_overlay<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let search_row = row![
        text_input("Buscar modelos Antigravity...", &app.model_search)
            .on_input(Message::ModelSearchChanged)
            .padding([6, 10])
            .size(12.5)
            .style(search_input(p)),
        button(icon(Icon::Refresh, 13.0, p.muted))
            .padding([6, 8])
            .style(icon_btn(p))
            .on_press(Message::RefreshAgy),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let q = app.model_search.to_lowercase();
    let mut list = column![].spacing(2);
    let mut shown = 0usize;

    for (idx, fam) in app.agy_families.iter().enumerate() {
        if !q.is_empty() && !fam.name.to_lowercase().contains(&q) {
            continue;
        }
        shown += 1;
        let selected = idx == app.agy_selected_family;
        let item = button(
            row![
                icon(Icon::Sparkle, 12.0, if selected { p.accent } else { p.muted }),
                text(&fam.name)
                    .size(12.5)
                    .font(if selected { MEDIUM } else { iced::Font::DEFAULT })
                    .color(if selected { p.text } else { p.text_2 }),
                horizontal_space(),
                if selected {
                    icon(Icon::Check, 13.0, p.accent)
                } else {
                    container(text("")).width(13).into()
                },
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(row_btn(p, selected))
        .on_press(Message::SelectModelFamily(idx));

        list = list.push(item);
    }

    if app.agy_families.is_empty() {
        let msg = if app.agy_loading_models {
            "Carregando modelos via `agy models`..."
        } else if let Some(err) = &app.agy_status_error {
            err.as_str()
        } else {
            "Nenhum modelo encontrado. Faça login com Google."
        };
        list = list.push(
            column![
                text(msg).size(12).color(p.muted),
                button(text("Entrar com Google (agy login)").size(12))
                    .padding([5, 10])
                    .style(secondary_btn(p))
                    .on_press(Message::AgyLogin),
            ]
            .spacing(8)
            .padding(8),
        );
    } else if shown == 0 {
        list = list.push(
            container(text("Nenhum modelo corresponde à busca.").size(12).color(p.muted))
                .padding(8),
        );
    }

    let mut effort_row = row![].spacing(5).align_y(Alignment::Center);
    if let Some(fam) = app.selected_family() {
        let has_efforts = fam.variants.iter().any(|m| m.effort.is_some());
        if has_efforts {
            effort_row = effort_row.push(
                text(effort_label_pt(&app.agy_selected_effort))
                    .size(11.5)
                    .font(MEDIUM)
                    .color(p.text_2),
            );
            effort_row = effort_row.push(horizontal_space());
            for eff in fam.variants.iter().filter_map(|m| m.effort.as_deref()) {
                let active = app.agy_selected_effort.eq_ignore_ascii_case(eff);
                effort_row = effort_row.push(
                    button(text(effort_label_pt(eff)).size(11.5).font(MEDIUM))
                        .padding([4, 9])
                        .style(tab_btn(p, active))
                        .on_press(Message::SelectEffort(eff.to_string())),
                );
            }
        } else {
            effort_row = effort_row.push(
                text("Esforço padrão gerenciado pelo modelo")
                    .size(11)
                    .color(p.muted),
            );
        }
    }

    let card = mouse_area(
        container(
            column![
                search_row,
                rule::Rule::horizontal(1).style(hairline(p)),
                scrollable(list).height(210).style(thin_scroll(p)),
                rule::Rule::horizontal(1).style(hairline(p)),
                effort_row,
            ]
            .spacing(8),
        )
        .width(340)
        .padding(10)
        .style(boxed(p.surface, p.border, 12.0)),
    )
    .on_press(Message::Noop);

    let backdrop = container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(Padding {
            top: 0.0,
            right: 24.0,
            bottom: 8.0,
            left: 24.0,
        });

    mouse_area(backdrop).on_press(Message::PopupEscape).into()
}

fn context_menu_overlay<'a>(p: Palette) -> Element<'a, Message> {
    let menu_item = |ic: Icon, label: &'static str, msg: Message| -> Element<'a, Message> {
        button(
            row![
                icon(ic, 14.5, p.text_2),
                text(label).size(13.0).color(p.text),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 10])
        .style(row_btn(p, false))
        .on_press(msg)
        .into()
    };

    let card = mouse_area(
        container(
            column![
                container(text("Adicionar contexto").size(11.5).color(p.muted))
                    .padding([5, 10]),
                menu_item(Icon::Paperclip, "Arquivos", Message::AttachFileToComposer),
                menu_item(Icon::Folder, "Pasta", Message::AttachFolderToComposer),
                menu_item(Icon::AtSign, "Menções", Message::TriggerComposerMentions),
                menu_item(Icon::ActionSquare, "Ações", Message::TriggerComposerActions),
                menu_item(Icon::Globe, "Navegador", Message::ContextActionBrowser),
            ]
            .spacing(1),
        )
        .width(214)
        .padding(6)
        .style(popover_card(p)),
    )
    .on_press(Message::Noop);

    let anchor_row = container(card)
        .max_width(740)
        .width(Length::Fill)
        .align_x(Alignment::Start);

    let backdrop = container(anchor_row)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::End)
        .padding(Padding {
            top: 0.0,
            right: 24.0,
            bottom: 6.0,
            left: 24.0,
        });

    mouse_area(backdrop).on_press(Message::PopupEscape).into()
}

fn composer_box<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let running = app.is_active_running();
    let has_text = !app.composer_input.trim().is_empty();
    let can_send = !running && (has_text || !app.composer_images.is_empty());

    let input = text_input(
        if running {
            "Turno em andamento — digite para enfileirar a próxima mensagem..."
        } else {
            "Pergunte qualquer coisa, @ para mencionar, / para ações"
        },
        &app.composer_input,
    )
    .id(composer_input_id())
    .on_input(Message::ComposerChanged)
    .on_submit(Message::SendPrompt)
    .padding([6, 4])
    .size(13.5)
    .style(bare_input(p));

    let attach_btn = button(icon(
        Icon::Plus,
        15.5,
        if app.context_menu_open {
            p.text
        } else {
            p.muted
        },
    ))
    .padding([6, 8])
    .style(tab_btn(p, app.context_menu_open))
    .on_press(Message::ToggleContextMenu);

    let (model_name, effort_opt) = app.selected_model_parts();
    let mut model_row = row![text(model_name).size(12.5).font(MEDIUM).color(p.text)]
        .spacing(6)
        .align_y(Alignment::Center);
    if let Some(eff) = effort_opt {
        model_row = model_row.push(text(eff).size(12.0).color(p.muted));
    }
    model_row = model_row.push(icon(Icon::ChevronDown, 12.0, p.muted));

    let model_btn = button(model_row)
        .padding([5, 9])
        .style(tab_btn(p, app.model_picker_open))
        .on_press(Message::ToggleModelPicker);

    let shield_color = match app.mode {
        Mode::Auto => p.accent,
        Mode::Plan => p.plan_text,
        Mode::AcceptEdits | Mode::Default => p.muted,
    };

    let mode_btn = button(
        row![
            icon(Icon::Shield, 13.5, shield_color),
            text(app.mode.label()).size(12.0).font(MEDIUM).color(p.text_2),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([5, 9])
    .style(selector_btn(p))
    .on_press(Message::ToggleMode);

    let send_el: Element<'a, Message> = if running {
        let stop_button =
            button(container(icon(Icon::Stop, 11.5, p.stop_fg)).center(Length::Fill))
                .width(30)
                .height(30)
                .padding(0)
                .style(stop_btn(p))
                .on_press(Message::CancelTurn);

        if has_text {
            let queue_btn = button(
                row![
                    icon(Icon::ArrowUp, 12.0, p.accent),
                    text("Enfileirar").size(11.5).font(MEDIUM).color(p.accent),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 9])
            .style(secondary_btn(p))
            .on_press(Message::SendPrompt);

            row![queue_btn, stop_button]
                .spacing(6)
                .align_y(Alignment::Center)
                .into()
        } else {
            stop_button.into()
        }
    } else if can_send {
        button(container(icon(Icon::ArrowUp, 14.0, p.on_accent)).center(Length::Fill))
            .width(30)
            .height(30)
            .padding(0)
            .style(send_btn(p, true))
            .on_press(Message::SendPrompt)
            .into()
    } else {
        button(container(icon(Icon::ArrowUp, 14.0, p.muted)).center(Length::Fill))
            .width(30)
            .height(30)
            .padding(0)
            .style(send_btn(p, false))
            .into()
    };

    let toolbar = row![
        attach_btn,
        model_btn,
        horizontal_space(),
        mode_btn,
        send_el,
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let mut composer_col = column![].spacing(6);

    if !app.composer_images.is_empty() || !app.composer_mentions.is_empty() {
        let mut strip = row![].spacing(6).align_y(Alignment::Center);
        for img in &app.composer_images {
            strip = strip.push(
                container(
                    row![
                        image(img.handle.clone()).width(36).height(28),
                        text(&img.name).size(10.5).color(p.text_2),
                        button(icon(Icon::Close, 10.0, p.muted))
                            .padding([2, 3])
                            .style(icon_btn(p))
                            .on_press(Message::RemoveComposerImage(img.id)),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([3, 6])
                .style(boxed(p.panel, p.border, 6.0)),
            );
        }
        for (idx, m) in app.composer_mentions.iter().enumerate() {
            let mut chip_row = row![].spacing(4).align_y(Alignment::Center);
            if matches!(m, MentionTarget::Directory(..)) {
                chip_row = chip_row.push(icon(Icon::Folder, 11.0, p.plan_text));
            }
            chip_row = chip_row
                .push(
                    text(m.chip_label())
                        .size(10.5)
                        .font(MONO)
                        .color(p.plan_text),
                )
                .push(
                    button(icon(Icon::Close, 10.0, p.muted))
                        .padding([1, 2])
                        .style(icon_btn(p))
                        .on_press(Message::RemoveComposerMention(idx)),
                );
            strip = strip.push(
                container(chip_row)
                    .padding([3, 7])
                    .style(chip(p.plan_bg, 5.0)),
            );
        }
        composer_col = composer_col.push(
            scrollable(strip)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(0).scroller_width(2),
                ))
                .style(thin_scroll(p)),
        );
    }

    if let Some(notice) = &app.composer_notice {
        composer_col = composer_col.push(text(notice).size(10.5).color(p.muted));
    }

    composer_col = composer_col.push(input).push(toolbar);

    let card = container(composer_col)
        .padding([11, 14])
        .max_width(740)
        .width(Length::Fill)
        .style(composer(p));

    let mut stack_col = column![].spacing(8).max_width(740).width(Length::Fill);

    if app.slash_menu_open && !app.slash_results.is_empty() {
        let header = text("COMANDOS RÁPIDOS (Tab / Enter)")
            .size(10.0)
            .font(MEDIUM)
            .color(p.muted);
        let mut menu = column![].spacing(2);
        for (idx, item) in app.slash_results.iter().enumerate() {
            let sel = idx == app.slash_selected;
            menu = menu.push(
                button(
                    row![
                        text(item.usage)
                            .size(12.0)
                            .font(MONO)
                            .color(if sel { p.accent } else { p.text }),
                        horizontal_space(),
                        text(item.description).size(11.0).color(p.muted),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(row_btn(p, sel))
                .on_press(Message::SelectSlashItem(idx)),
            );
        }
        stack_col = stack_col.push(
            container(
                column![
                    header,
                    container(scrollable(menu).height(Length::Shrink).style(thin_scroll(p)))
                        .max_height(260)
                        .width(Length::Fill),
                ]
                .spacing(4),
            )
            .padding(8)
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0)),
        );
    } else if app.mention_menu_open && !app.mention_results.is_empty() {
        let mut menu = column![
            text("MENCIONAR CONTEXTO (@)")
                .size(10.0)
                .font(MEDIUM)
                .color(p.muted),
        ]
        .spacing(2);
        for (idx, item) in app.mention_results.iter().enumerate() {
            let sel = idx == app.mention_selected;
            menu = menu.push(
                button(
                    row![
                        text(&item.label)
                            .size(12.0)
                            .font(MONO)
                            .color(if sel { p.plan_text } else { p.text }),
                        horizontal_space(),
                        text(&item.detail).size(11.0).color(p.muted),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(row_btn(p, sel))
                .on_press(Message::SelectMentionItem(idx)),
            );
        }
        stack_col = stack_col.push(
            container(scrollable(menu).height(Length::Shrink).style(thin_scroll(p)))
                .padding(8)
                .max_height(220)
                .width(Length::Fill)
                .style(boxed(p.surface, p.border, 10.0)),
        );
    }

    if let Some(req) = app
        .active_runtime()
        .and_then(|r| r.pending_permission.as_ref())
    {
        let mut opts_row = row![].spacing(6).align_y(Alignment::Center);
        for (i, opt) in req.options.iter().enumerate() {
            let btn_style = if i == 0 {
                button(text(&opt.name).size(12).font(MEDIUM))
                    .padding([5, 11])
                    .style(primary_btn(p))
            } else {
                button(text(&opt.name).size(12).font(MEDIUM))
                    .padding([5, 11])
                    .style(secondary_btn(p))
            };
            opts_row = opts_row.push(
                btn_style.on_press(Message::RespondPermission(
                    req.rpc_id,
                    Some(opt.option_id.clone()),
                )),
            );
        }
        opts_row = opts_row.push(horizontal_space()).push(
            button(text("Cancelar").size(12))
                .padding([5, 10])
                .style(secondary_btn(p))
                .on_press(Message::RespondPermission(req.rpc_id, None)),
        );

        let heading = if req.is_question {
            "PERGUNTA DO AGENTE"
        } else {
            "PERMISSÃO NECESSÁRIA"
        };
        let mut perm_col = column![
            text(heading).size(10.5).font(MEDIUM).color(p.accent),
            text(&req.title).size(13.0).color(p.text),
        ]
        .spacing(6);
        if let Some(w) = &req.warning {
            perm_col = perm_col.push(text(w).size(12.0).color(p.minus));
        }
        perm_col = perm_col.push(opts_row);

        stack_col = stack_col.push(
            container(perm_col)
                .padding([10, 14])
                .width(Length::Fill)
                .style(boxed(p.surface, p.accent, 12.0)),
        );
    }

    if let Some(pq) = app
        .active_runtime()
        .and_then(|r| r.pending_questions.as_ref())
    {
        stack_col = stack_col.push(question_bar_view(pq, p));
    }

    if let Some(queued) = app
        .active_runtime()
        .map(|r| &r.queued_prompts)
        .filter(|q| !q.is_empty())
    {
        let count = queued.len();
        let preview = preview_queued_prompt(queued.front().map(String::as_str).unwrap_or(""));
        let mut queue_row = row![
            icon(Icon::Clock, 12.5, p.accent),
            text(format!("Na fila ({}): {}", count, preview))
                .size(12.0)
                .color(p.text_2),
            horizontal_space(),
        ]
        .spacing(7)
        .align_y(Alignment::Center);

        if !running {
            queue_row = queue_row.push(
                button(
                    row![
                        icon(Icon::Send, 11.0, p.accent),
                        text("Enviar").size(11.5).color(p.accent),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([3, 7])
                .style(icon_btn(p))
                .on_press(Message::DispatchNextQueuedPrompt),
            );
        }

        if count > 1 {
            queue_row = queue_row.push(
                button(text("Remover").size(11.5).color(p.muted))
                    .padding([3, 7])
                    .style(icon_btn(p))
                    .on_press(Message::RemoveQueuedPrompt(0)),
            );
            queue_row = queue_row.push(
                button(text("Limpar").size(11.5).color(p.minus))
                    .padding([3, 7])
                    .style(icon_btn(p))
                    .on_press(Message::ClearQueuedPrompts),
            );
        } else {
            queue_row = queue_row.push(
                button(
                    row![
                        icon(Icon::Close, 11.0, p.muted),
                        text("Remover").size(11.5).color(p.muted),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([3, 7])
                .style(icon_btn(p))
                .on_press(Message::RemoveQueuedPrompt(0)),
            );
        }

        stack_col = stack_col.push(
            container(queue_row)
                .padding([6, 12])
                .width(Length::Fill)
                .style(boxed(p.surface, p.border, 10.0)),
        );
    }

    stack_col = stack_col.push(card);

    // Orca-style metadata strip directly below the floating composer.
    let proj_name = app
        .active_project()
        .map(|pr| pr.name.as_str())
        .unwrap_or("Workspace");
    let wt_branch = app
        .active_conversation()
        .and_then(|c| c.worktree_branch.as_deref())
        .unwrap_or("local");
    let account_label = if !app.agy_families.is_empty() {
        "Conta Google"
    } else {
        "Entrar com Google"
    };

    let meta_strip = row![
        row![
            icon(Icon::Folder, 11.5, p.muted),
            text(proj_name).size(11).color(p.muted),
            icon(Icon::GitBranch, 11.5, p.muted),
            text(wt_branch.strip_prefix("tucano/").unwrap_or(wt_branch))
                .size(11)
                .font(MONO)
                .color(p.muted),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
        horizontal_space(),
        button(
            row![
                icon(Icon::User, 11.5, p.muted),
                text(account_label).size(11).color(p.muted),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([2, 6])
        .style(icon_btn(p))
        .on_press(Message::SetPage(crate::model::Page::Settings)),
    ]
    .padding([2, 4])
    .width(Length::Fill)
    .align_y(Alignment::Center);

    stack_col = stack_col.push(meta_strip);

    container(stack_col)
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 24.0,
            bottom: 10.0,
            left: 24.0,
        })
        .into()
}

fn question_bar_view<'a>(pq: &'a PendingQuestions, p: Palette) -> Element<'a, Message> {
    let total = pq.questions.len();
    let q_idx = pq.active_index.min(total.saturating_sub(1));
    let Some(q) = pq.questions.get(q_idx) else {
        return container(column![]).into();
    };
    let answered = pq.answered_count();
    let can_submit = pq.can_submit();

    let heading = if total > 1 {
        "PERGUNTAS DO AGENTE"
    } else {
        "PERGUNTA DO AGENTE"
    };
    let mut header = row![
        icon(Icon::HelpCircle, 13.5, p.accent),
        text(heading).size(10.5).font(MEDIUM).color(p.accent),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if total > 1 {
        let mut steps_row = row![].spacing(4).align_y(Alignment::Center);
        for i in 0..total {
            let is_active = i == q_idx;
            let is_answered = pq.is_question_answered(i);
            let label_row = if is_answered && !is_active {
                row![
                    icon(Icon::Check, 10.0, p.ok),
                    text(format!("{}", i + 1)).size(10.5).font(MEDIUM),
                ]
                .spacing(3)
                .align_y(Alignment::Center)
            } else {
                row![text(format!("{}", i + 1)).size(10.5).font(MEDIUM)]
                    .align_y(Alignment::Center)
            };
            steps_row = steps_row.push(
                button(label_row)
                    .padding([2, 7])
                    .style(question_step_btn(p, is_active, is_answered))
                    .on_press(Message::QuestionNavigate(i)),
            );
        }
        header = header
            .push(steps_row)
            .push(text(format!("{} / {}", q_idx + 1, total)).size(10.5).color(p.muted));
    }

    let mode_label = if q.is_multi_select {
        "Múltipla escolha"
    } else {
        "Escolha 1"
    };
    header = header
        .push(
            container(text(mode_label).size(10.0).font(MEDIUM).color(p.muted))
                .padding([2, 6])
                .style(chip(p.pill, 5.0)),
        )
        .push(horizontal_space())
        .push(
            button(icon(Icon::Close, 12.5, p.muted))
                .padding([3, 5])
                .style(icon_btn(p))
                .on_press(Message::DismissQuestions),
        );

    let mut opts_col = column![].spacing(6);
    for (opt_idx, raw_opt) in q.options.iter().enumerate() {
        let is_selected = pq
            .selected
            .get(q_idx)
            .is_some_and(|sel| sel.contains(&opt_idx));
        let (clean_label, is_recommended) = split_recommended_prefix(raw_opt);
        let indicator = if q.is_multi_select {
            if is_selected {
                icon(Icon::CheckSquare, 14.0, p.accent)
            } else {
                icon(Icon::Square, 14.0, p.muted)
            }
        } else if is_selected {
            icon(Icon::CircleDot, 14.0, p.accent)
        } else {
            icon(Icon::Circle, 14.0, p.muted)
        };
        let num_badge = container(
            text(format!("{}", opt_idx + 1))
                .size(10.5)
                .font(MONO)
                .color(if is_selected { p.accent } else { p.muted }),
        )
        .padding([1, 6])
        .style(chip(p.pill, 4.0));

        let mut opt_row = row![
            indicator,
            num_badge,
            text(clean_label)
                .size(12.5)
                .color(p.text)
                .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if is_recommended {
            opt_row = opt_row.push(
                container(
                    text("Recomendado")
                        .size(10.0)
                        .font(MEDIUM)
                        .color(p.plan_text),
                )
                .padding([2, 7])
                .style(chip(p.plan_bg, 5.0)),
            );
        }

        opts_col = opts_col.push(
            button(opt_row)
                .width(Length::Fill)
                .padding([7, 10])
                .style(question_option_btn(p, is_selected))
                .on_press(Message::QuestionSelectOption(q_idx, opt_idx)),
        );
    }

    let other_selected = pq.other_selected.get(q_idx).copied().unwrap_or(false);
    let other_text = pq.other_texts.get(q_idx).map(String::as_str).unwrap_or("");
    let other_indicator = if q.is_multi_select {
        if other_selected {
            icon(Icon::CheckSquare, 14.0, p.accent)
        } else {
            icon(Icon::Square, 14.0, p.muted)
        }
    } else if other_selected {
        icon(Icon::CircleDot, 14.0, p.accent)
    } else {
        icon(Icon::Circle, 14.0, p.muted)
    };
    let other_num = q.options.len() + 1;
    let on_other_submit = if q_idx + 1 < total {
        Message::QuestionNext
    } else {
        Message::SubmitQuestions
    };
    let other_row = row![
        button(other_indicator)
            .padding([2, 2])
            .style(bare_btn(p))
            .on_press(Message::QuestionToggleOther(q_idx)),
        container(
            text(format!("{}", other_num))
                .size(10.5)
                .font(MONO)
                .color(if other_selected { p.accent } else { p.muted }),
        )
        .padding([1, 6])
        .style(chip(p.pill, 4.0)),
        text_input("Outro... digite sua resposta", other_text)
            .on_input(move |s| Message::QuestionOtherChanged(q_idx, s))
            .on_submit(on_other_submit)
            .size(12.5)
            .padding([2, 4])
            .width(Length::Fill)
            .style(bare_input(p)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    opts_col = opts_col.push(
        container(other_row)
            .padding([5, 10])
            .width(Length::Fill)
            .style(boxed(
                if other_selected { p.plan_bg } else { p.surface },
                if other_selected { p.accent } else { p.border },
                8.0,
            )),
    );

    let mut footer = row![].spacing(6).align_y(Alignment::Center);
    if total > 1 {
        let prev_btn = {
            let b = button(
                row![
                    icon(Icon::ChevronLeft, 12.0, if q_idx > 0 { p.text } else { p.muted }),
                    text("Anterior").size(11.5).color(if q_idx > 0 { p.text } else { p.muted }),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 9])
            .style(secondary_btn(p));
            if q_idx > 0 {
                b.on_press(Message::QuestionPrev)
            } else {
                b
            }
        };
        let next_btn = {
            let has_next = q_idx + 1 < total;
            let b = button(
                row![
                    text("Próxima").size(11.5).color(if has_next { p.text } else { p.muted }),
                    icon(Icon::ChevronRight, 12.0, if has_next { p.text } else { p.muted }),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 9])
            .style(secondary_btn(p));
            if has_next {
                b.on_press(Message::QuestionNext)
            } else {
                b
            }
        };
        footer = footer
            .push(prev_btn)
            .push(next_btn)
            .push(
                text(format!("{}/{} respondidas", answered, total))
                    .size(11.0)
                    .color(p.muted),
            );
    }

    let submit_label = if total > 1 {
        "Enviar respostas"
    } else {
        "Enviar resposta"
    };
    let submit_btn = if can_submit {
        button(
            row![
                icon(Icon::Send, 11.5, p.on_accent),
                text(submit_label).size(12.0).font(MEDIUM),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(primary_btn(p))
        .on_press(Message::SubmitQuestions)
    } else {
        button(
            row![
                icon(Icon::Send, 11.5, p.muted),
                text(submit_label).size(12.0).font(MEDIUM).color(p.muted),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(secondary_btn(p))
    };

    footer = footer
        .push(horizontal_space())
        .push(
            button(text("Dispensar").size(12.0))
                .padding([6, 10])
                .style(secondary_btn(p))
                .on_press(Message::DismissQuestions),
        )
        .push(submit_btn);

    let body = column![
        header,
        text(&q.question).size(13.5).font(MEDIUM).color(p.text),
        container(scrollable(opts_col).height(Length::Shrink).style(thin_scroll(p)))
            .max_height(240)
            .width(Length::Fill),
        footer,
    ]
    .spacing(10);

    container(body)
        .padding([12, 14])
        .width(Length::Fill)
        .style(boxed(p.surface, p.accent, 12.0))
        .into()
}
