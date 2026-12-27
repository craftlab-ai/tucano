use std::path::PathBuf;

use iced::widget::{button, column, container, horizontal_space, row, scrollable, text};
use iced::{Alignment, Element, Length};

use crate::lsp::LspKind;
use crate::model::Page;
use crate::state::{Message, TucanoApp};
use crate::theme::{boxed, chip, primary_btn, secondary_btn, thin_scroll, Palette, MEDIUM, MONO, SEMIBOLD};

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

    let mut col = column![
        text("Automações e Workflows")
            .size(20)
            .font(SEMIBOLD)
            .color(p.text),
        text("Tarefas agendadas (cron) entrarão na v2 junto ao motor de API. Abaixo estão os arquivos de workflow encontrados no workspace atual:")
            .size(13)
            .color(p.muted),
    ]
    .spacing(10);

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

    let mut col = column![
        text("Customizações (Skills, Rules e Instruções)")
            .size(20)
            .font(SEMIBOLD)
            .color(p.text),
        text("Arquivos de regras e instruções detectados no workspace ativo:")
            .size(13)
            .color(p.muted),
    ]
    .spacing(10);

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
            col = col.push(file_link_card(rel.clone(), full.clone(), p));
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
