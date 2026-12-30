use iced::widget::{button, column, container, horizontal_space, row, rule, scrollable, text};
use iced::{Alignment, Border, Element, Length, Padding};

use crate::state::{FleetBucket, FleetCard, Message, TucanoApp};
use crate::theme::{
    boxed, chip, fill, hairline, icon_btn, secondary_btn, thin_scroll, Palette, MEDIUM, MONO,
};
use crate::ui::icons::{icon, icon_box, Icon, SIZE_SM, SIZE_XS};

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let cards = app.fleet_cards();
    let total = cards.len();

    let mut attention = Vec::new();
    let mut running = Vec::new();
    let mut review = Vec::new();
    let mut idle = Vec::new();

    for card in cards {
        match card.bucket {
            FleetBucket::Attention => attention.push(card),
            FleetBucket::Running => running.push(card),
            FleetBucket::Review => review.push(card),
            FleetBucket::Idle => idle.push(card),
        }
    }

    let hdr = row![
        icon(Icon::Overview, SIZE_SM, p.accent),
        text("Visão de Frota").size(15).font(MEDIUM).color(p.text),
        container(text(format!("{total}")).size(11).color(p.muted))
            .padding([2, 7])
            .style(chip(p.hover, 4.0)),
        horizontal_space(),
        text("Ctrl+Shift+O").size(11).font(MONO).color(p.muted),
        button(icon_box(Icon::Close, SIZE_SM, 24.0, p.muted))
            .padding([6, 7])
            .style(icon_btn(p))
            .on_press(Message::ToggleFleet),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let board = row![
        fleet_column(
            "Precisa de Atenção",
            Icon::AlertTriangle,
            p.minus,
            attention,
            "Nenhum agente aguardando ação.",
            p,
        ),
        fleet_column(
            "Executando",
            Icon::MessageSquare,
            p.accent,
            running,
            "Nenhum turno em execução.",
            p,
        ),
        fleet_column(
            "Worktree / Revisão",
            Icon::GitBranch,
            p.plus,
            review,
            "Nenhum worktree parado.",
            p,
        ),
        fleet_column(
            "Idle",
            Icon::CheckSquare,
            p.muted,
            idle,
            "Sem conversas livres.",
            p,
        ),
    ]
    .spacing(12)
    .width(Length::Fill)
    .height(Length::Fill);

    let card = container(
        column![
            hdr,
            rule::Rule::horizontal(1).style(hairline(p)),
            board,
        ]
        .spacing(12)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .padding(Padding::from([14, 16]))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(boxed(p.panel, p.hairline, 12.0));

    container(card)
        .padding(Padding::from([20, 24]))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(fill(iced::Color { a: 0.72, ..p.bg }))
        .into()
}

fn fleet_column<'a>(
    title: &'a str,
    col_icon: Icon,
    accent: iced::Color,
    cards: Vec<FleetCard>,
    empty_msg: &'a str,
    p: Palette,
) -> Element<'a, Message> {
    let count = cards.len();
    let header = row![
        icon(col_icon, SIZE_SM, accent),
        text(title).size(12.5).font(MEDIUM).color(p.text),
        horizontal_space(),
        container(text(format!("{count}")).size(10.5).color(p.muted))
            .padding([1, 6])
            .style(chip(p.hover, 4.0)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let mut list = column![].spacing(8).width(Length::Fill);
    if cards.is_empty() {
        list = list.push(
            container(text(empty_msg).size(11.5).color(p.muted))
                .padding([12, 10])
                .width(Length::Fill),
        );
    } else {
        for c in cards {
            list = list.push(fleet_card(c, accent, p));
        }
    }

    container(
        column![
            header,
            rule::Rule::horizontal(1).style(hairline(p)),
            scrollable(list).style(thin_scroll(p)).height(Length::Fill),
        ]
        .spacing(8)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .padding(Padding::from([10, 10]))
    .width(Length::FillPortion(1))
    .height(Length::Fill)
    .style(boxed(p.bg, p.hairline, 8.0))
    .into()
}

fn fleet_card<'a>(card: FleetCard, accent: iced::Color, p: Palette) -> Element<'a, Message> {
    let mut body = column![
        row![
            text(card.project_name).size(10.5).color(p.muted),
            horizontal_space(),
            container(text(card.status_label).size(10).color(accent))
                .padding([1, 6])
                .style(move |_| container::Style {
                    border: Border {
                        radius: 4.0.into(),
                        width: 1.0,
                        color: iced::Color { a: 0.45, ..accent },
                    },
                    background: Some(iced::Background::Color(iced::Color { a: 0.12, ..accent })),
                    ..Default::default()
                }),
        ]
        .align_y(Alignment::Center),
        text(card.title).size(12.5).font(MEDIUM).color(p.text),
    ]
    .spacing(5)
    .width(Length::Fill);

    if let Some(branch) = card.branch {
        body = body.push(
            row![
                icon(Icon::GitBranch, SIZE_XS, p.muted),
                text(branch).size(10.5).font(MONO).color(p.muted),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }

    if let Some(cp) = card.checkpoint {
        let preview = if cp.chars().count() > 72 {
            let s: String = cp.chars().take(72).collect();
            format!("{s}...")
        } else {
            cp
        };
        body = body.push(text(preview).size(11).color(p.muted));
    }

    body = body.push(
        row![
            horizontal_space(),
            button(text("Abrir").size(11))
                .padding([3, 10])
                .style(secondary_btn(p))
                .on_press(Message::OpenFleetCard(card.conv_id)),
        ]
        .align_y(Alignment::Center),
    );

    container(body)
        .padding(Padding::from([10, 10]))
        .width(Length::Fill)
        .style(boxed(p.panel, p.hairline, 7.0))
        .into()
}
