use std::path::PathBuf;

use iced::widget::{button, column, container, horizontal_space, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length};

use crate::lsp::LspKind;
use crate::model::Page;
use crate::state::{Message, TucanoApp};
use crate::theme::{
    bare_input, boxed, chip, primary_btn, search_input, secondary_btn, thin_scroll, Palette, MEDIUM,
    MONO, SEMIBOLD,
};

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let content: Element<'a, Message> = match app.page {
        Page::Automations => automations_page(app, p),
        Page::Customizations => customizations_page(app, p),
        Page::Settings => settings_page(app, p),
        Page::Conversation => column![].into(),
    };

    scrollable(
        container(container(content).max_width(760).width(Length::Fill))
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
    let docs = &app.cached_customization_docs;

    let header_actions = row![
        text("Customizações (Skills, Rules e Instruções)")
            .size(20)
            .font(SEMIBOLD)
            .color(p.text),
        horizontal_space(),
        button(text("+ Nova Skill").size(12))
            .padding([5, 11])
            .style(primary_btn(p))
            .on_press(Message::ToggleSkillForm),
        button(text("AGENTS.md").size(12))
            .padding([5, 10])
            .style(secondary_btn(p))
            .on_press(Message::CreateAgentsMdFile),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut col = column![
        header_actions,
        text("Gerencie skills (.agents/skills/*/SKILL.md) e regras do workspace ativo:")
            .size(13)
            .color(p.muted),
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

    if docs.is_empty() {
        col = col.push(
            container(
                text("Nenhum arquivo AGENTS.md, GEMINI.md, CLAUDE.md ou pasta de skills encontrado neste projeto.")
                    .size(12.5)
                    .color(p.muted),
            )
            .padding(14)
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0)),
        );
    } else {
        for (rel, full) in docs {
            let card = container(
                row![
                    column![
                        text(rel).size(13).font(MEDIUM).color(p.text),
                        text(full.display().to_string()).size(11).font(MONO).color(p.muted),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Usar no chat").size(11.5))
                        .padding([4, 9])
                        .style(secondary_btn(p))
                        .on_press(Message::UseCustomizationInChat(rel.clone())),
                    button(text("Editar").size(11.5))
                        .padding([4, 9])
                        .style(secondary_btn(p))
                        .on_press(Message::OpenFile(full.clone())),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([10, 12])
            .width(Length::Fill)
            .style(boxed(p.surface, p.border, 10.0));
            col = col.push(card);
        }
    }

    col.into()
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

    let mut quota_col = column![].spacing(4);
    if app.agy_quotas.is_empty() {
        quota_col = quota_col.push(
            text("Nenhuma cota carregada ainda. Clique em 'Atualizar modelos/cota' ou faça login.")
                .size(12)
                .color(p.muted),
        );
    } else {
        for q in &app.agy_quotas {
            let line = if q.resets_at.is_empty() {
                format!("{} — {}: {}", q.bucket, q.window, q.remaining)
            } else {
                format!(
                    "{} — {}: {} (reset {})",
                    q.bucket, q.window, q.remaining, q.resets_at
                )
            };
            quota_col = quota_col.push(text(line).size(12).font(MONO).color(p.text_2));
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
                    text_input(
                        "Cabeçalhos opcionais (ex.: Authorization=Bearer token)",
                        &app.mcp_kv_input,
                    )
                    .size(12)
                    .font(MONO)
                    .padding([7, 10])
                    .style(search_input(p))
                    .on_input(Message::McpKvChanged),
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
                    text_input(
                        "Variáveis de ambiente opcionais (CHAVE=VALOR)",
                        &app.mcp_kv_input,
                    )
                    .size(12)
                    .font(MONO)
                    .padding([7, 10])
                    .style(search_input(p))
                    .on_input(Message::McpKvChanged),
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
        let is_selected = app.active_provider == st.provider;
        let status_txt = if st.is_installed() {
            "Instalado"
        } else {
            "Não encontrado no PATH"
        };
        let status_color = if st.is_installed() { p.ok } else { p.muted };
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
        } else if st.is_installed() {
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
                    text("Detecta CLIs oficiais instaladas no PATH (sem leitura de credenciais internas).")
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
