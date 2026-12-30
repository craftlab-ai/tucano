use std::path::PathBuf;

use iced::widget::{
    button, column, container, horizontal_space, progress_bar, row, scrollable, text, text_editor,
    text_input,
};
use iced::{Alignment, Border, Element, Length};

use crate::agy::{format_quota, QuotaLevel, QuotaStatus};
use crate::lsp::LspKind;
use crate::model::Page;
use crate::state::{
    filter_customizations, CustomizationFilter, CustomizationItem, CustomizationKind,
    CustomizationScope, Message, TucanoApp,
};
use crate::theme::{
    bare_input, boxed, chip, code_editor, primary_btn, search_input, secondary_btn, tab_btn,
    thin_scroll, Palette, MEDIUM, MONO, SEMIBOLD,
};
use crate::ui::icons::{icon, Icon, SIZE_SM, SIZE_XS};

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let content: Element<'a, Message> = match app.page {
        Page::Automations => automations_page(app, p),
        Page::Customizations => customizations_page(app, p),
        Page::Settings => settings_page(app, p),
        Page::Conversation | Page::Plugins => column![].into(),
    };

    scrollable(
        container(container(content).max_width(820).width(Length::Fill))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(28),
    )
    .height(Length::Fill)
    .width(Length::Fill)
    .style(thin_scroll(p))
    .into()
}

fn automations_page<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let workflow_files = &app.cached_workflow_files;
    let now = chrono::Local::now();

    let header = row![
        column![
            text("Automações e Tarefas Agendadas (Cron)")
                .size(20)
                .font(SEMIBOLD)
                .color(p.text),
            text("Agende prompts recorrentes que executam turnos reais via ACP no projeto selecionado.")
                .size(13)
                .color(p.muted),
        ]
        .spacing(4),
        horizontal_space(),
        button(text("+ Nova automação").size(12.5))
            .padding([6, 12])
            .style(primary_btn(p))
            .on_press(Message::OpenNewCronForm),
    ]
    .align_y(Alignment::Center);

    let mut col = column![header].spacing(12);

    if app.cron_form_open {
        let mut presets_row = row![text("Presets:").size(11.5).color(p.muted)]
            .spacing(6)
            .align_y(Alignment::Center);
        for (label, expr) in crate::scheduler::CRON_PRESETS {
            presets_row = presets_row.push(
                button(text(*label).size(11))
                    .padding([3, 8])
                    .style(secondary_btn(p))
                    .on_press(Message::CronPresetSelected((*expr).to_string())),
            );
        }

        let mut form = column![
            text("Nova tarefa agendada").size(14).font(SEMIBOLD).color(p.text),
            text_input("Nome (ex.: Resumo diário do Git)", &app.cron_name_input)
                .on_input(Message::CronNameChanged)
                .padding([7, 10])
                .size(12.5)
                .style(search_input(p)),
            text_input("Expressão cron (5 campos: min hora dia mês dia_semana)", &app.cron_expr_input)
                .on_input(Message::CronExprChanged)
                .padding([7, 10])
                .size(12.5)
                .font(MONO)
                .style(search_input(p)),
            presets_row,
            text_input("Prompt a executar no agente...", &app.cron_prompt_input)
                .on_input(Message::CronPromptChanged)
                .padding([7, 10])
                .size(12.5)
                .style(search_input(p)),
        ]
        .spacing(8);

        if let Some(err) = &app.cron_error {
            form = form.push(text(err).size(12).color(p.minus));
        }

        form = form.push(
            row![
                button(text("Salvar automação").size(12.5))
                    .padding([6, 12])
                    .style(primary_btn(p))
                    .on_press(Message::CronSave),
                button(text("Cancelar").size(12.5))
                    .padding([6, 12])
                    .style(secondary_btn(p))
                    .on_press(Message::CancelCronForm),
            ]
            .spacing(8),
        );

        col = col.push(
            container(form)
                .padding(14)
                .width(Length::Fill)
                .style(boxed(p.surface, p.border, 10.0)),
        );
    }

    if app.scheduled_tasks.is_empty() {
        col = col.push(
            container(
                text("Nenhuma tarefa cron cadastrada ainda. Clique em '+ Nova automação' para criar a primeira.")
                    .size(12.5)
                    .color(p.muted),
            )
            .padding(14)
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0)),
        );
    } else {
        for task in &app.scheduled_tasks {
            let proj_name = app
                .projects
                .iter()
                .find(|pr| pr.id == task.project_id)
                .map(|pr| pr.name.as_str())
                .unwrap_or("Projeto ativo");
            let next_str = crate::scheduler::next_run_label(&task.cron_expr, now);
            let status_label = if task.enabled { "Ativa" } else { "Pausada" };
            let status_color = if task.enabled { p.ok } else { p.muted };

            let mut actions = row![
                button(text("Executar agora").size(11.5))
                    .padding([4, 9])
                    .style(primary_btn(p))
                    .on_press(Message::RunScheduledTaskNow(task.id)),
                button(text(if task.enabled { "Pausar" } else { "Ativar" }).size(11.5))
                    .padding([4, 9])
                    .style(secondary_btn(p))
                    .on_press(Message::ToggleScheduledTask(task.id)),
            ]
            .spacing(6);

            if let Some(conv_id) = task.last_conversation_id {
                actions = actions.push(
                    button(text("Abrir conversa").size(11.5))
                        .padding([4, 9])
                        .style(secondary_btn(p))
                        .on_press(Message::SelectConversation(conv_id)),
                );
            }

            actions = actions.push(
                button(text("Remover").size(11.5))
                    .padding([4, 9])
                    .style(secondary_btn(p))
                    .on_press(Message::DeleteScheduledTask(task.id)),
            );

            let meta = format!(
                "Projeto: {} · Cron: {} · Próxima: {}{}",
                proj_name,
                task.cron_expr,
                next_str,
                task.last_run
                    .as_ref()
                    .map(|lr| format!(" · Última: {}", lr))
                    .unwrap_or_default()
            );

            col = col.push(
                container(
                    column![
                        row![
                            text(&task.name).size(14).font(SEMIBOLD).color(p.text),
                            horizontal_space(),
                            container(text(status_label).size(11).color(status_color))
                                .padding([2, 8])
                                .style(chip(p.panel, 6.0)),
                        ]
                        .align_y(Alignment::Center),
                        text(meta).size(11.5).font(MONO).color(p.muted),
                        text(&task.prompt).size(12.5).color(p.text_2),
                        actions,
                    ]
                    .spacing(6),
                )
                .padding(14)
                .width(Length::Fill)
                .style(boxed(p.surface, p.border, 10.0)),
            );
        }
    }

    col = col.push(
        text("Workflows detectados no workspace (.agent/workflows e .github/workflows)")
            .size(14)
            .font(SEMIBOLD)
            .color(p.text),
    );

    if workflow_files.is_empty() {
        col = col.push(
            container(
                text("Nenhum arquivo de workflow encontrado em .agent/workflows ou .github/workflows neste projeto.")
                    .size(12.5)
                    .color(p.muted),
            )
            .padding(14)
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0)),
        );
    } else {
        for (rel, full) in workflow_files {
            col = col.push(file_link_card(rel.clone(), full.clone(), p));
        }
    }

    col.into()
}

fn customizations_page<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let all_docs = &app.cached_customization_docs;
    let total_count = all_docs.len();
    let project_count = all_docs
        .iter()
        .filter(|d| d.scope == CustomizationScope::Project)
        .count();
    let global_count = all_docs
        .iter()
        .filter(|d| d.scope == CustomizationScope::Global)
        .count();
    let visible = filter_customizations(all_docs, app.customization_filter, &app.customization_search);

    let header_actions = row![
        text("Customizações (Skills, Rules e Instruções)")
            .size(20)
            .font(SEMIBOLD)
            .color(p.text),
        horizontal_space(),
        button(
            text("+ Nova Skill")
                .size(12)
                .wrapping(text::Wrapping::None)
        )
        .padding([5, 11])
        .style(primary_btn(p))
        .on_press(Message::ToggleSkillForm),
        button(
            text("AGENTS.md")
                .size(12)
                .wrapping(text::Wrapping::None)
        )
        .padding([5, 10])
        .style(secondary_btn(p))
        .on_press(Message::CreateAgentsMdFile),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let filter_btn = |label: String, target: CustomizationFilter| {
        let active = app.customization_filter == target;
        button(
            text(label)
                .size(12)
                .font(if active { MEDIUM } else { iced::Font::DEFAULT })
                .wrapping(text::Wrapping::None),
        )
        .padding([5, 11])
        .style(tab_btn(p, active))
        .on_press(Message::SetCustomizationFilter(target))
    };

    let mut filter_bar = row![
        container(
            row![
                filter_btn(format!("Todas ({})", total_count), CustomizationFilter::All),
                filter_btn(format!("Projeto ({})", project_count), CustomizationFilter::Project),
                filter_btn(format!("Globais ({})", global_count), CustomizationFilter::Global),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding(3)
        .style(boxed(p.panel, p.hairline, 9.0)),
        text_input("Filtrar por nome, caminho ou descrição...", &app.customization_search)
            .on_input(Message::CustomizationSearchChanged)
            .padding([6, 10])
            .size(12)
            .width(Length::Fill)
            .style(search_input(p)),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if !app.customization_search.is_empty() {
        filter_bar = filter_bar.push(
            button(text("Limpar").size(11.5).wrapping(text::Wrapping::None))
                .padding([5, 9])
                .style(secondary_btn(p))
                .on_press(Message::CustomizationSearchChanged(String::new())),
        );
    }

    let mut col = column![
        header_actions,
        text("Gerencie skills e regras do workspace ativo e dos diretórios globais do usuário.")
            .size(13)
            .color(p.muted),
        filter_bar,
    ]
    .spacing(10);

    if let Some(notice) = &app.skill_notice {
        col = col.push(
            container(text(notice).size(12).color(p.ok))
                .padding([6, 10])
                .width(Length::Fill)
                .style(boxed(p.ok_bg, p.border, 8.0)),
        );
    }

    if app.skill_form_open {
        let form = container(
            column![
                text("Criar nova Skill (.agents/skills/<nome>/SKILL.md)")
                    .size(13)
                    .font(SEMIBOLD)
                    .color(p.text),
                text_input("Nome da skill (ex.: code-review-local)", &app.skill_name_input)
                    .on_input(Message::SkillNameChanged)
                    .padding([6, 10])
                    .size(12.5)
                    .style(bare_input(p)),
                text_input("Descrição curta de quando ativar...", &app.skill_desc_input)
                    .on_input(Message::SkillDescChanged)
                    .on_submit(Message::CreateSkillFile)
                    .padding([6, 10])
                    .size(12.5)
                    .style(bare_input(p)),
                row![
                    button(text("Criar e abrir no Editor").size(12))
                        .padding([5, 12])
                        .style(primary_btn(p))
                        .on_press(Message::CreateSkillFile),
                    button(text("Cancelar").size(12))
                        .padding([5, 10])
                        .style(secondary_btn(p))
                        .on_press(Message::ToggleSkillForm),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .padding(14)
        .width(Length::Fill)
        .style(boxed(p.surface, p.border, 10.0));
        col = col.push(form);
    }

    if visible.is_empty() {
        let empty_msg = if !app.customization_search.trim().is_empty() {
            "Nenhuma customização corresponde ao filtro digitado."
        } else {
            match app.customization_filter {
                CustomizationFilter::Project => {
                    "Nenhuma skill ou regra local encontrada no projeto ativo. Crie uma com '+ Nova Skill' ou alterne para 'Globais'."
                }
                CustomizationFilter::Global => {
                    "Nenhuma skill ou regra global encontrada em ~/.gemini ou ~/.agents."
                }
                CustomizationFilter::All => {
                    "Nenhum arquivo AGENTS.md, GEMINI.md, CLAUDE.md ou skill encontrado no projeto ou no escopo global."
                }
            }
        };
        col = col.push(
            container(text(empty_msg).size(12.5).color(p.muted))
                .padding(14)
                .width(Length::Fill)
                .style(boxed(p.surface, p.border, 10.0)),
        );
    } else if app.customization_filter == CustomizationFilter::All {
        let proj_visible: Vec<&CustomizationItem> = visible
            .iter()
            .copied()
            .filter(|i| i.scope == CustomizationScope::Project)
            .collect();
        let glob_visible: Vec<&CustomizationItem> = visible
            .iter()
            .copied()
            .filter(|i| i.scope == CustomizationScope::Global)
            .collect();

        if !proj_visible.is_empty() {
            col = col.push(
                text(format!("Projeto ativo ({})", proj_visible.len()))
                    .size(12.5)
                    .font(SEMIBOLD)
                    .color(p.muted),
            );
            for item in proj_visible {
                col = col.push(customization_card(item, p));
            }
        }
        if !glob_visible.is_empty() {
            col = col.push(
                text(format!("Globais do usuário ({})", glob_visible.len()))
                    .size(12.5)
                    .font(SEMIBOLD)
                    .color(p.muted),
            );
            for item in glob_visible {
                col = col.push(customization_card(item, p));
            }
        }
    } else {
        for item in visible {
            col = col.push(customization_card(item, p));
        }
    }

    col.into()
}

fn customization_card<'a>(item: &'a CustomizationItem, p: Palette) -> Element<'a, Message> {
    let (scope_label, scope_bg, scope_fg) = match item.scope {
        CustomizationScope::Project => ("Projeto", p.ok_bg, p.ok),
        CustomizationScope::Global => ("Global", p.plan_bg, p.plan_text),
    };
    let (kind_label, kind_icon, icon_color) = match item.kind {
        CustomizationKind::Skill => ("Skill", Icon::Sparkle, p.accent),
        CustomizationKind::Rule => ("Regra", Icon::FileText, p.muted),
    };
    let chat_ref = match item.scope {
        CustomizationScope::Project => item.label.clone(),
        CustomizationScope::Global => item.path.display().to_string(),
    };

    let mut info = column![
        row![
            icon(kind_icon, SIZE_SM, icon_color),
            text(&item.name).size(13).font(SEMIBOLD).color(p.text),
            container(text(scope_label).size(10.5).color(scope_fg))
                .padding([1, 7])
                .style(chip(scope_bg, 999.0)),
            container(text(kind_label).size(10.5).color(p.muted))
                .padding([1, 7])
                .style(chip(p.hover, 999.0)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(3)
    .width(Length::Fill);

    if let Some(desc) = &item.description {
        info = info.push(text(desc).size(12).color(p.text_2));
    }
    info = info.push(text(&item.label).size(11).font(MONO).color(p.muted));

    container(
        row![
            info,
            row![
                button(
                    text("Abrir no Editor")
                        .size(11.5)
                        .wrapping(text::Wrapping::None)
                )
                .padding([5, 10])
                .style(secondary_btn(p))
                .on_press(Message::OpenFile(item.path.clone())),
                button(
                    text("Usar no chat")
                        .size(11.5)
                        .wrapping(text::Wrapping::None)
                )
                .padding([5, 10])
                .style(secondary_btn(p))
                .on_press(Message::UseCustomizationInChat(chat_ref)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(boxed(p.surface, p.border, 10.0))
    .into()
}

fn settings_page<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let theme_name = match app.theme_mode {
        crate::theme::ThemeMode::Dark => "Escuro Editorial",
        crate::theme::ThemeMode::Light => "Claro",
    };

    let proj_info = app
        .active_project()
        .map(|pr| format!("{} ({})", pr.name, pr.path.display()))
        .unwrap_or_else(|| "Nenhum".into());

    let agy_badge = if !app.agy_families.is_empty() {
        ("Conectado via agy", p.ok)
    } else if app.agy_available {
        ("Aguardando login", p.accent)
    } else {
        ("agy ausente", p.minus)
    };

    let mut quota_col = column![].spacing(8);
    if app.agy_quotas.is_empty() {
        let msg = if app.agy_loading_usage {
            "Carregando cotas da assinatura Antigravity...".to_string()
        } else if let Some(err) = &app.agy_usage_error {
            format!("Cota indisponível: {}", err)
        } else {
            "Nenhuma cota carregada ainda. Clique em 'Atualizar modelos/cota' ou faça login."
                .to_string()
        };
        quota_col = quota_col.push(text(msg).size(12).color(p.muted));
    } else {
        let now_utc = chrono::Utc::now();
        for q in &app.agy_quotas {
            quota_col = quota_col.push(quota_row_card(q, now_utc, p));
        }
    }

    let mut agy_card = column![
        row![
            text("Assinatura Google Antigravity (CLI oficial `agy`)")
                .size(14)
                .font(MEDIUM)
                .color(p.text),
            horizontal_space(),
            container(text(agy_badge.0).size(11).color(agy_badge.1))
                .padding([2, 8])
                .style(chip(p.hover, 999.0)),
        ]
        .align_y(Alignment::Center),
        text(format!(
            "Modelo selecionado: {}  |  Famílias disponíveis: {}",
            app.selected_model_display(),
            app.agy_families.len()
        ))
        .size(12.5)
        .color(p.text_2),
        quota_col,
        row![
            button(text("Entrar com Google (agy login)").size(12))
                .padding([6, 12])
                .style(primary_btn(p))
                .on_press(Message::AgyLogin),
            button(text("Atualizar modelos/cota").size(12))
                .padding([6, 12])
                .style(secondary_btn(p))
                .on_press(Message::RefreshAgy),
            button(text("Sair (agy logout)").size(12))
                .padding([6, 12])
                .style(secondary_btn(p))
                .on_press(Message::AgyLogout),
        ]
        .spacing(8),
    ]
    .spacing(10);

    if let Some(err) = &app.agy_status_error {
        agy_card = agy_card.push(text(err).size(12).color(p.minus));
    }

    column![
        text("Configurações").size(20).font(SEMIBOLD).color(p.text),
        container(agy_card)
            .padding(16)
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 12.0)),
        container(
            column![
                row![
                    column![
                        text("Aparência").size(14).font(MEDIUM).color(p.text),
                        text(format!("Tema atual: {}", theme_name))
                            .size(12.5)
                            .color(p.muted),
                    ]
                    .spacing(3),
                    horizontal_space(),
                    button(text("Alternar tema").size(12.5))
                        .padding([7, 14])
                        .style(primary_btn(p))
                        .on_press(Message::ToggleTheme),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .padding(16)
        .width(Length::Fill)
        .style(boxed(p.surface, p.border, 12.0)),
        container(
            column![
                text("Workspace Ativo").size(14).font(MEDIUM).color(p.text),
                text(proj_info).size(12).font(MONO).color(p.muted),
                text("Arquivos, git diff e terminal executam diretamente nesta pasta (ou no Git worktree da conversa ativa).")
                    .size(12.5)
                    .color(p.muted),
            ]
            .spacing(6),
        )
        .padding(16)
        .width(Length::Fill)
        .style(boxed(p.surface, p.border, 12.0)),
        lsp_settings_card(app, p),
        mcp_settings_card(app, p),
        providers_settings_card(app, p),
    ]
    .spacing(14)
    .into()
}

fn quota_row_card<'a>(
    quota: &'a crate::agy::AgyQuota,
    now_utc: chrono::DateTime<chrono::Utc>,
    p: Palette,
) -> Element<'a, Message> {
    let fq = format_quota(quota, now_utc);

    match fq.status {
        QuotaStatus::Percentage(pct) => {
            let bar_color = match fq.level() {
                Some(QuotaLevel::Healthy) => p.ok,
                Some(QuotaLevel::Moderate) => p.badge_text,
                Some(QuotaLevel::Warning) => p.accent,
                Some(QuotaLevel::Critical) | None => p.minus,
            };

            let track_bg = p.pill;
            let bar = progress_bar(0.0..=100.0, f32::from(pct))
                .height(7)
                .style(move |_| progress_bar::Style {
                    background: track_bg.into(),
                    bar: bar_color.into(),
                    border: Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                });

            let mut body = column![
                row![
                    text(fq.label).size(12.5).font(MEDIUM).color(p.text),
                    horizontal_space(),
                    row![
                        text(format!("{}%", pct))
                            .size(13)
                            .font(SEMIBOLD)
                            .color(bar_color),
                        text("restante").size(11).color(p.muted),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                ]
                .align_y(Alignment::Center),
                bar,
            ]
            .spacing(6);

            if let Some(reset) = fq.reset_label {
                body = body.push(
                    row![
                        icon(Icon::Clock, SIZE_XS, p.muted),
                        text(reset).size(11.5).color(p.muted),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                );
            }

            container(body)
                .padding([10, 12])
                .width(Length::Fill)
                .style(boxed(p.panel, p.hairline, 8.0))
                .into()
        }
        QuotaStatus::Disabled => {
            let mut body = column![row![
                text(fq.label).size(12.5).font(MEDIUM).color(p.muted),
                horizontal_space(),
                container(text("Desabilitada").size(10.5).color(p.muted))
                    .padding([2, 8])
                    .style(chip(p.hover, 999.0)),
            ]
            .align_y(Alignment::Center)]
            .spacing(4);

            if let Some(reset) = fq.reset_label {
                body = body.push(
                    row![
                        icon(Icon::Clock, SIZE_XS, p.muted),
                        text(reset).size(11.5).color(p.muted),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                );
            }

            container(body)
                .padding([9, 12])
                .width(Length::Fill)
                .style(boxed(p.panel, p.hairline, 8.0))
                .into()
        }
        QuotaStatus::Unknown(_) => container(
            row![
                text(fq.raw_fallback)
                    .size(12)
                    .font(MONO)
                    .color(p.text_2)
                    .width(Length::Fill),
                container(text("Bruto").size(10.5).color(p.muted))
                    .padding([2, 8])
                    .style(chip(p.hover, 999.0)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([9, 12])
        .width(Length::Fill)
        .style(boxed(p.panel, p.hairline, 8.0))
        .into(),
    }
}

fn lsp_settings_card<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let mut servers_col = column![].spacing(5);
    for kind in LspKind::ALL {
        let found = app
            .cached_lsp_detected
            .iter()
            .find(|(k, _)| *k == kind)
            .is_some_and(|(_, ok)| *ok);
        servers_col = servers_col.push(
            row![
                text(kind.label()).size(12).font(MONO).color(p.text),
                horizontal_space(),
                container(
                    text(if found { "Detectado" } else { "Ausente no PATH" })
                        .size(10.5)
                        .color(if found { p.ok } else { p.muted }),
                )
                .padding([2, 7])
                .style(chip(if found { p.ok_bg } else { p.hover }, 999.0)),
            ]
            .align_y(Alignment::Center),
        );
    }

    container(
        column![
            row![
                column![
                    text("Inteligência de Editor (LSP)").size(14).font(MEDIUM).color(p.text),
                    text("Diagnósticos em tempo real sob demanda ao abrir arquivos no Editor.")
                        .size(12.5)
                        .color(p.muted),
                ]
                .spacing(3),
                horizontal_space(),
                button(text(if app.lsp_enabled { "Desativar LSP" } else { "Ativar LSP" }).size(12))
                    .padding([6, 12])
                    .style({
                        let enabled = app.lsp_enabled;
                        move |t, s| {
                            if enabled {
                                secondary_btn(p)(t, s)
                            } else {
                                primary_btn(p)(t, s)
                            }
                        }
                    })
                    .on_press(Message::ToggleLspEnabled),
            ]
            .align_y(Alignment::Center),
            servers_col,
        ]
        .spacing(10),
    )
    .padding(16)
    .width(Length::Fill)
    .style(boxed(p.surface, p.border, 12.0))
    .into()
}

fn mcp_settings_card<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let mut body = column![
        row![
            column![
                text("Servidores MCP (Model Context Protocol)")
                    .size(14)
                    .font(MEDIUM)
                    .color(p.text),
                text("Conecte ferramentas externas locais (Stdio) ou remotas (HTTP) às sessões ACP.")
                    .size(12.5)
                    .color(p.muted),
            ]
            .spacing(3),
            horizontal_space(),
            container(
                text(if app.acp_mcp_capabilities.http {
                    "Stdio + HTTP"
                } else {
                    "Stdio"
                })
                .size(10.5)
                .color(p.ok),
            )
            .padding([3, 8])
            .style(chip(p.ok_bg, 999.0)),
            button(text("+ Adicionar").size(12))
                .padding([6, 12])
                .style(primary_btn(p))
                .on_press(Message::OpenNewMcpForm),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if app.mcp_servers.is_empty() && !app.mcp_form_open {
        body = body.push(
            text("Nenhum servidor MCP configurado no Tucano. Servidores já configurados no `agy` continuam disponíveis automaticamente.")
                .size(12)
                .color(p.muted),
        );
    } else if !app.mcp_servers.is_empty() {
        let mut list = column![].spacing(6);
        for srv in &app.mcp_servers {
            let unsupported_http = !srv.is_supported_by(app.acp_mcp_capabilities);
            let status_label = if !srv.enabled {
                "Inativo"
            } else if unsupported_http {
                "HTTP indisponível"
            } else {
                "Ativo"
            };
            let status_color = if !srv.enabled {
                p.muted
            } else if unsupported_http {
                p.plan_text
            } else {
                p.ok
            };
            let status_bg = if !srv.enabled {
                p.hover
            } else if unsupported_http {
                p.plan_bg
            } else {
                p.ok_bg
            };

            list = list.push(
                container(
                    row![
                        column![
                            row![
                                text(&srv.name).size(12.5).font(MEDIUM).color(p.text),
                                container(
                                    text(srv.transport_label()).size(10).font(MONO).color(p.muted),
                                )
                                .padding([1, 6])
                                .style(chip(p.hover, 999.0)),
                                container(text(status_label).size(10).color(status_color))
                                    .padding([1, 6])
                                    .style(chip(status_bg, 999.0)),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                            text(srv.summary()).size(11.5).font(MONO).color(p.muted),
                        ]
                        .spacing(3)
                        .width(Length::Fill),
                        row![
                            button(
                                text(if srv.enabled { "Desativar" } else { "Ativar" }).size(11.5),
                            )
                            .padding([4, 9])
                            .style(secondary_btn(p))
                            .on_press(Message::ToggleMcpServer(srv.id)),
                            button(text("Editar").size(11.5))
                                .padding([4, 9])
                                .style(secondary_btn(p))
                                .on_press(Message::EditMcpServer(srv.id)),
                            button(text("Remover").size(11.5))
                                .padding([4, 9])
                                .style(secondary_btn(p))
                                .on_press(Message::DeleteMcpServer(srv.id)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .padding([10, 12])
                .width(Length::Fill)
                .style(boxed(p.panel, p.hairline, 8.0)),
            );
        }
        body = body.push(list);
    }

    if app.mcp_form_open {
        let form_title = if app.mcp_editing_id.is_some() {
            "Editar servidor MCP"
        } else {
            "Novo servidor MCP"
        };
        let is_http = app.mcp_transport_is_http;

        let mut form = column![
            text(form_title).size(13).font(MEDIUM).color(p.text),
            row![
                text_input("Nome (ex.: filesystem, github, vercel)", &app.mcp_name_input)
                    .size(12.5)
                    .padding([7, 10])
                    .style(search_input(p))
                    .on_input(Message::McpNameChanged),
                button(text("Stdio (local)").size(11.5))
                    .padding([6, 10])
                    .style(move |t, s| {
                        if !is_http {
                            primary_btn(p)(t, s)
                        } else {
                            secondary_btn(p)(t, s)
                        }
                    })
                    .on_press(Message::McpTransportChanged(false)),
                button(text("HTTP (remoto)").size(11.5))
                    .padding([6, 10])
                    .style(move |t, s| {
                        if is_http {
                            primary_btn(p)(t, s)
                        } else {
                            secondary_btn(p)(t, s)
                        }
                    })
                    .on_press(Message::McpTransportChanged(true)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8);

        if is_http {
            form = form
                .push(
                    text_input("URL (ex.: https://mcp.exemplo.com/mcp)", &app.mcp_url_input)
                        .size(12.5)
                        .font(MONO)
                        .padding([7, 10])
                        .style(search_input(p))
                        .on_input(Message::McpUrlChanged),
                )
                .push(
                    text_editor(&app.mcp_kv_content)
                        .placeholder("Cabeçalhos opcionais, um por linha (ex.: Authorization=Bearer token)")
                        .size(12)
                        .font(MONO)
                        .padding([7, 10])
                        .height(Length::Fixed(68.0))
                        .style(code_editor(p, 0.25))
                        .on_action(Message::McpKvAction),
                );
        } else {
            form = form
                .push(
                    text_input("Comando executável (ex.: npx, uvx, node)", &app.mcp_command_input)
                        .size(12.5)
                        .font(MONO)
                        .padding([7, 10])
                        .style(search_input(p))
                        .on_input(Message::McpCommandChanged),
                )
                .push(
                    text_input(
                        "Argumentos (ex.: -y @modelcontextprotocol/server-filesystem .)",
                        &app.mcp_args_input,
                    )
                    .size(12)
                    .font(MONO)
                    .padding([7, 10])
                    .style(search_input(p))
                    .on_input(Message::McpArgsChanged),
                )
                .push(
                    text_editor(&app.mcp_kv_content)
                        .placeholder("Variáveis de ambiente opcionais, uma por linha (CHAVE=VALOR)")
                        .size(12)
                        .font(MONO)
                        .padding([7, 10])
                        .height(Length::Fixed(68.0))
                        .style(code_editor(p, 0.25))
                        .on_action(Message::McpKvAction),
                );
        }

        if let Some(err) = &app.mcp_error {
            form = form.push(text(err).size(11.5).color(p.minus));
        }

        form = form.push(
            row![
                horizontal_space(),
                button(text("Cancelar").size(12))
                    .padding([6, 12])
                    .style(secondary_btn(p))
                    .on_press(Message::CancelMcpForm),
                button(text("Salvar servidor").size(12))
                    .padding([6, 12])
                    .style(primary_btn(p))
                    .on_press(Message::SaveMcpServer),
            ]
            .spacing(8),
        );

        body = body.push(
            container(form)
                .padding(12)
                .width(Length::Fill)
                .style(boxed(p.panel, p.border, 10.0)),
        );
    }

    body = body.push(
        text("Alterações em servidores MCP passam a valer para novas conversas ou ao reconectar a sessão ACP.")
            .size(11.5)
            .color(p.muted),
    );

    container(body)
        .padding(16)
        .width(Length::Fill)
        .style(boxed(p.surface, p.border, 12.0))
        .into()
}

fn providers_settings_card<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let mut list = column![].spacing(6);
    for st in &app.detected_providers {
        let installed = st.is_installed();
        let supported = st.provider.execution_supported();
        let is_selected = supported && app.active_provider == st.provider;
        let status_txt = st.provider.status_badge(installed);
        let status_color = if installed && supported {
            p.ok
        } else {
            p.muted
        };
        let path_hint = st
            .binary_path
            .as_ref()
            .map(|pb| pb.display().to_string())
            .unwrap_or_else(|| format!("CLI esperada: {}", st.provider.binary_name()));

        let mut row_el = row![
            column![
                text(st.provider.label()).size(12.5).font(MEDIUM).color(p.text),
                text(path_hint).size(11).font(MONO).color(p.muted),
            ]
            .spacing(2),
            horizontal_space(),
            container(text(status_txt).size(10.5).color(status_color))
                .padding([2, 8])
                .style(chip(p.panel, 6.0)),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if is_selected {
            row_el = row_el.push(
                container(text("Ativo").size(10.5).color(p.accent))
                    .padding([2, 8])
                    .style(chip(p.panel, 6.0)),
            );
        } else if supported && installed {
            row_el = row_el.push(
                button(text("Selecionar").size(11.5))
                    .padding([4, 9])
                    .style(secondary_btn(p))
                    .on_press(Message::SelectProvider(st.provider)),
            );
        }

        list = list.push(
            container(row_el)
                .padding([8, 10])
                .width(Length::Fill)
                .style(boxed(p.panel, p.hairline, 8.0)),
        );
    }

    container(
        column![
            row![
                column![
                    text("Provedores CLI (BYOS)")
                        .size(14)
                        .font(MEDIUM)
                        .color(p.text),
                    text("Google Antigravity é o motor de execução ativo via ACP oficial. Outras CLIs no PATH são apenas detectadas (sem leitura de credenciais internas).")
                        .size(12.5)
                        .color(p.muted),
                ]
                .spacing(3),
                horizontal_space(),
                button(text("Redetectar").size(11.5))
                    .padding([5, 10])
                    .style(secondary_btn(p))
                    .on_press(Message::RefreshProviders),
            ]
            .align_y(Alignment::Center),
            list,
        ]
        .spacing(10),
    )
    .padding(16)
    .width(Length::Fill)
    .style(boxed(p.surface, p.border, 12.0))
    .into()
}

fn file_link_card<'a>(rel: String, full: PathBuf, p: Palette) -> Element<'a, Message> {
    container(
        row![
            text(rel).size(12.5).font(MONO).color(p.text),
            horizontal_space(),
            button(text("Abrir").size(12))
                .padding([4, 10])
                .style(secondary_btn(p))
                .on_press(Message::OpenFile(full)),
        ]
        .align_y(Alignment::Center),
    )
    .padding([10, 14])
    .width(Length::Fill)
    .style(boxed(p.surface, p.border, 10.0))
    .into()
}
