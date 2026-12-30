//! Área de Plugins do Tucano inspirada no layout de marketplace do Orca Dev.
//!
//! Todos os itens são reais (plugins locais do projeto, plugins em
//! `%APPDATA%\Tucano\plugins`, plugins globais em `~/.gemini/config/plugins`
//! e servidores MCP configurados).

use iced::widget::{
    button, column, container, horizontal_space, row, scrollable, text, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};

use crate::model::Page;
use crate::plugins::{
    filter_plugins, PluginCategory, PluginEntry, PluginInstallFilter, PluginScope,
};
use crate::state::{Message, TucanoApp};
use crate::theme::{
    bare_input, boxed, chip, icon_btn, primary_btn, search_input, secondary_btn, selector_btn,
    tab_btn, thin_scroll, Palette, MEDIUM, MONO, SEMIBOLD,
};
use crate::ui::icons::{icon, icon_box, Icon, SIZE_LG, SIZE_SM, SIZE_XL, SIZE_XS};

const GRID_COLUMNS: usize = 3;

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let all = &app.cached_plugins;
    let total_count = all.len();
    let installed_count = all.iter().filter(|pl| pl.installed).count();
    let not_installed_count = total_count.saturating_sub(installed_count);

    let visible = filter_plugins(
        all,
        app.plugin_install_filter,
        app.plugin_category,
        &app.plugin_search,
        app.plugin_sort,
    );

    // 1. Cabeçalho superior ("Plugins  N" + "+ Adicionar plugin")
    let header = row![
        row![
            text("Plugins").size(20).font(SEMIBOLD).color(p.text),
            text(format!("{}", installed_count))
                .size(13)
                .font(MONO)
                .color(p.muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        horizontal_space(),
        button(
            row![icon(Icon::Plus, SIZE_SM, p.on_accent), text("Adicionar plugin").size(12).wrapping(text::Wrapping::None)]
                .spacing(6)
                .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(primary_btn(p))
        .on_press(Message::TogglePluginForm),
        button(icon_box(Icon::Refresh, SIZE_SM, 26.0, p.muted))
            .padding([6, 7])
            .style(secondary_btn(p))
            .on_press(Message::RefreshPlugins),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    // 2. Barra de filtro segmentada + campo "Pesquisar plugins"
    let seg_btn = |label: String, target: PluginInstallFilter| {
        let active = app.plugin_install_filter == target;
        button(
            text(label)
                .size(12)
                .font(if active { MEDIUM } else { iced::Font::DEFAULT })
                .wrapping(text::Wrapping::None),
        )
        .padding([5, 11])
        .style(tab_btn(p, active))
        .on_press(Message::SetPluginInstallFilter(target))
    };

    let segmented = container(
        row![
            seg_btn(format!("Todos {}", total_count), PluginInstallFilter::All),
            seg_btn(
                format!("Instalados {}", installed_count),
                PluginInstallFilter::Installed,
            ),
            seg_btn(
                format!("Não instalado {}", not_installed_count),
                PluginInstallFilter::NotInstalled,
            ),
        ]
        .spacing(2)
        .align_y(Alignment::Center),
    )
    .padding(3)
    .style(boxed(p.panel, p.hairline, 9.0));

    let search_box = container(
        row![
            icon(Icon::Search, SIZE_SM, p.muted),
            text_input("Pesquisar plugins", &app.plugin_search)
                .on_input(Message::PluginSearchChanged)
                .padding([5, 4])
                .size(12.5)
                .width(Length::Fill)
                .style(search_input(p)),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([2, 10])
    .width(Length::Fill)
    .style(boxed(p.surface, p.border, 9.0));

    let mut search_bar = row![segmented, search_box]
        .spacing(10)
        .align_y(Alignment::Center);

    if !app.plugin_search.is_empty() {
        search_bar = search_bar.push(
            button(text("Limpar").size(11.5).wrapping(text::Wrapping::None))
                .padding([6, 10])
                .style(secondary_btn(p))
                .on_press(Message::PluginSearchChanged(String::new())),
        );
    }

    // 3. Faixa horizontal de categorias com ícones vetoriais (estilo Orca Dev)
    let mut cat_row = row![].spacing(6).align_y(Alignment::Center);
    for cat in PluginCategory::FILTERS {
        let active = app.plugin_category == cat;
        let fg = if active { p.accent } else { p.text_2 };
        let bg = if active {
            Color {
                a: 0.14,
                ..p.accent
            }
        } else {
            p.surface
        };
        let border = if active { p.accent } else { p.hairline };
        let pill = button(
            row![
                icon(category_icon(cat), SIZE_SM, fg),
                text(cat.label())
                    .size(12)
                    .font(if active { MEDIUM } else { iced::Font::DEFAULT })
                    .color(if active { p.text } else { p.text_2 })
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([5, 11])
        .style(move |_, status| {
            let hover_bg = if active {
                bg
            } else {
                Color {
                    a: 0.08,
                    ..p.text
                }
            };
            iced::widget::button::Style {
                background: Some(match status {
                    iced::widget::button::Status::Hovered => hover_bg.into(),
                    _ => bg.into(),
                }),
                text_color: if active { p.text } else { p.text_2 },
                border: Border {
                    color: border,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: Default::default(),
            }
        })
        .on_press(Message::SetPluginCategory(cat));

        cat_row = cat_row.push(pill);
    }

    let categories_strip = scrollable(cat_row)
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(0).scroller_width(0),
        ))
        .width(Length::Fill);

    // 4. Sub-cabeçalho da seção + ordenação
    let section_bar = row![
        row![
            text(app.plugin_category.label())
                .size(13)
                .font(SEMIBOLD)
                .color(p.text),
            text("·").size(13).color(p.muted),
            text(format!("{}", visible.len()))
                .size(12.5)
                .font(MONO)
                .color(p.muted),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        horizontal_space(),
        button(
            row![
                text(app.plugin_sort.label())
                    .size(11.5)
                    .color(p.text_2)
                    .wrapping(text::Wrapping::None),
                icon(Icon::ChevronDown, SIZE_XS, p.muted),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([4, 10])
        .style(selector_btn(p))
        .on_press(Message::CyclePluginSort),
    ]
    .align_y(Alignment::Center);

    let mut content = column![header, search_bar, categories_strip, section_bar]
        .spacing(12)
        .width(Length::Fill);

    // Notificação opcional
    if let Some(notice) = &app.plugin_notice {
        content = content.push(
            container(
                row![
                    text(notice).size(12).color(p.ok),
                    horizontal_space(),
                    button(icon_box(Icon::Close, SIZE_XS, 20.0, p.muted))
                        .padding(2)
                        .style(icon_btn(p))
                        .on_press(Message::ClearPluginNotice),
                ]
                .align_y(Alignment::Center),
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(boxed(p.ok_bg, p.ok_border, 8.0)),
        );
    }

    // Formulário inline "+ Adicionar plugin"
    if app.plugin_form_open {
        content = content.push(add_plugin_form(app, p));
    }

    // 5. Grid de 3 colunas de cards (ou estado vazio honesto)
    if visible.is_empty() {
        let empty_msg = match app.plugin_install_filter {
            PluginInstallFilter::NotInstalled => {
                "Nenhum plugin remoto pendente. O Tucano exibe apenas plugins reais instalados localmente, no workspace ou em MCP."
            }
            _ if !app.plugin_search.trim().is_empty() => {
                "Nenhum plugin corresponde ao filtro de pesquisa atual."
            }
            _ => {
                "Nenhum plugin encontrado nesta categoria. Clique em \"+ Adicionar plugin\" para criar um pacote local em .agents/plugins/ ou configure servidores MCP em Configurações."
            }
        };
        content = content.push(
            container(
                column![
                    icon(Icon::Grid, SIZE_XL, p.muted),
                    text(empty_msg).size(12.5).color(p.muted),
                    row![
                        button(text("Criar plugin local").size(12).wrapping(text::Wrapping::None))
                            .padding([6, 12])
                            .style(secondary_btn(p))
                            .on_press(Message::TogglePluginForm),
                        button(text("Ir para Configurações MCP").size(12).wrapping(text::Wrapping::None))
                            .padding([6, 12])
                            .style(secondary_btn(p))
                            .on_press(Message::SetPage(Page::Settings)),
                    ]
                    .spacing(8),
                ]
                .spacing(10)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(32)
            .center_x(Length::Fill)
            .style(boxed(p.panel, p.hairline, 12.0)),
        );
    } else {
        let mut grid = column![].spacing(10).width(Length::Fill);
        for chunk in visible.chunks(GRID_COLUMNS) {
            let mut r = row![].spacing(10).width(Length::Fill);
            for pl in chunk {
                r = r.push(plugin_card(pl, p));
            }
            // Preencher colunas restantes para manter alinhamento de 3 colunas
            for _ in chunk.len()..GRID_COLUMNS {
                r = r.push(container(text("")).width(Length::Fill));
            }
            grid = grid.push(r);
        }
        content = content.push(grid);
    }

    scrollable(
        container(content)
            .padding(Padding {
                top: 18.0,
                right: 22.0,
                bottom: 24.0,
                left: 22.0,
            })
            .width(Length::Fill),
    )
    .style(thin_scroll(p))
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn add_plugin_form<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let mut cat_pills = row![].spacing(5).align_y(Alignment::Center);
    for cat in [
        PluginCategory::Skills,
        PluginCategory::Rules,
        PluginCategory::Agents,
        PluginCategory::Themes,
        PluginCategory::Integrations,
    ] {
        let active = app.plugin_new_category == cat;
        cat_pills = cat_pills.push(
            button(text(cat.label()).size(11.5).wrapping(text::Wrapping::None))
                .padding([4, 9])
                .style(tab_btn(p, active))
                .on_press(Message::PluginNewCategoryChanged(cat)),
        );
    }

    container(
        column![
            row![
                text("Adicionar plugin local (.agents/plugins/<nome>/)")
                    .size(13)
                    .font(SEMIBOLD)
                    .color(p.text),
                horizontal_space(),
                button(icon_box(Icon::Close, SIZE_SM, 24.0, p.muted))
                    .padding(3)
                    .style(icon_btn(p))
                    .on_press(Message::TogglePluginForm),
            ]
            .align_y(Alignment::Center),
            row![
                text_input("Nome do plugin (ex.: meu-toolkit)", &app.plugin_name_input)
                    .on_input(Message::PluginNameChanged)
                    .padding([6, 10])
                    .size(12.5)
                    .width(Length::FillPortion(2))
                    .style(bare_input(p)),
                text_input("Descrição curta...", &app.plugin_desc_input)
                    .on_input(Message::PluginDescChanged)
                    .on_submit(Message::CreatePluginScaffold)
                    .padding([6, 10])
                    .size(12.5)
                    .width(Length::FillPortion(3))
                    .style(bare_input(p)),
            ]
            .spacing(8),
            row![
                text("Categoria:").size(11.5).color(p.muted),
                cat_pills,
                horizontal_space(),
                button(text("Cancelar").size(12).wrapping(text::Wrapping::None))
                    .padding([5, 11])
                    .style(secondary_btn(p))
                    .on_press(Message::TogglePluginForm),
                button(text("Criar plugin").size(12).wrapping(text::Wrapping::None))
                    .padding([5, 12])
                    .style(primary_btn(p))
                    .on_press(Message::CreatePluginScaffold),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(boxed(p.panel, p.border, 10.0))
    .into()
}

fn plugin_card<'a>(pl: &'a PluginEntry, p: Palette) -> Element<'a, Message> {
    let accent = category_color(pl.category, p);
    let thumb = container(icon(category_icon(pl.category), SIZE_LG, accent))
        .width(Length::Fixed(52.0))
        .height(Length::Fixed(40.0))
        .center_x(52.0)
        .center_y(40.0)
        .style(boxed(
            Color { a: 0.12, ..accent },
            Color { a: 0.28, ..accent },
            7.0,
        ));

    let mut title_row = row![
        text(truncate_chars(&pl.name, 26))
            .size(12.5)
            .font(SEMIBOLD)
            .color(if pl.enabled { p.text } else { p.muted })
            .wrapping(text::Wrapping::None),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    if pl.verified {
        title_row = title_row.push(icon(Icon::Check, SIZE_XS, p.accent));
    }

    if let Some(ver) = &pl.version {
        title_row = title_row.push(
            text(format!("v{}", ver.trim_start_matches('v')))
                .size(10.0)
                .font(MONO)
                .color(p.muted)
                .wrapping(text::Wrapping::None),
        );
    }

    let stats = pl.stats_summary();
    let meta_text = if stats.is_empty() {
        pl.author.clone()
    } else {
        format!("{} · {}", pl.author, stats)
    };

    let mut meta_row = row![
        text(truncate_chars(&meta_text, 28))
            .size(10.5)
            .color(p.muted)
            .wrapping(text::Wrapping::None),
        container(
            text(pl.scope.label())
                .size(9.5)
                .font(MEDIUM)
                .color(p.badge_text)
                .wrapping(text::Wrapping::None),
        )
        .padding([1, 5])
        .style(chip(p.badge_bg, 4.0)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !pl.enabled {
        meta_row = meta_row.push(
            container(
                text("Pausado")
                    .size(9.5)
                    .font(MEDIUM)
                    .color(p.minus)
                    .wrapping(text::Wrapping::None),
            )
            .padding([1, 5])
            .style(chip(p.minus_bg, 4.0)),
        );
    }

    let info_col = column![
        title_row,
        text(truncate_chars(&pl.description, 46))
            .size(11.0)
            .color(p.text_2)
            .wrapping(text::Wrapping::None),
        meta_row,
    ]
    .spacing(3)
    .width(Length::Fill);

    let open_target = pl.readme_path.as_ref().or(pl.source_path.as_ref());
    let action_col: Element<'a, Message> = if pl.scope == PluginScope::Mcp {
        button(
            text("Config")
                .size(11.5)
                .wrapping(text::Wrapping::None),
        )
        .padding([4, 10])
        .style(secondary_btn(p))
        .on_press(Message::SetPage(Page::Settings))
        .into()
    } else {
        let toggle_label = if pl.enabled { "Ativo" } else { "Ativar" };
        let toggle_btn = button(
            text(toggle_label)
                .size(11.0)
                .color(if pl.enabled { p.ok } else { p.text_2 })
                .wrapping(text::Wrapping::None),
        )
        .padding([4, 9])
        .style(secondary_btn(p))
        .on_press(Message::TogglePluginEnabled(pl.id.clone()));

        if let Some(target) = open_target.filter(|t| t.is_file()) {
            let open_btn = button(
                text("Abrir")
                    .size(11.0)
                    .wrapping(text::Wrapping::None),
            )
            .padding([4, 9])
            .style(secondary_btn(p))
            .on_press(Message::OpenPluginFile(target.clone()));
            column![open_btn, toggle_btn]
                .spacing(4)
                .align_x(Alignment::End)
                .into()
        } else {
            toggle_btn.into()
        }
    };

    container(
        row![thumb, info_col, action_col]
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(boxed(p.surface, p.border, 10.0))
    .into()
}

fn category_icon(cat: PluginCategory) -> Icon {
    match cat {
        PluginCategory::All => Icon::Layers,
        PluginCategory::Themes => Icon::Palette,
        PluginCategory::Skills => Icon::Sparkle,
        PluginCategory::Rules => Icon::Shield,
        PluginCategory::Agents => Icon::User,
        PluginCategory::Mcp => Icon::Sliders,
        PluginCategory::Integrations => Icon::Code,
    }
}

fn category_color(cat: PluginCategory, p: Palette) -> Color {
    match cat {
        PluginCategory::Themes => p.accent,
        PluginCategory::Skills => p.ok,
        PluginCategory::Rules => p.plan_text,
        PluginCategory::Agents => p.badge_text,
        PluginCategory::Mcp => p.accent_hover,
        PluginCategory::Integrations | PluginCategory::All => p.text_2,
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max || max <= 3 {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 3).collect();
    out.push_str("...");
    out
}
