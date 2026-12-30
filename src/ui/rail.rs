//! Orca-inspired vertical Activity Rail (`40px`), always visible on the far left.

use iced::widget::{button, column, container, horizontal_space, stack, vertical_space};
use iced::{Alignment, Color, Element, Length};

use crate::model::Page;
use crate::state::{Message, TucanoApp};
use crate::theme::{chip, fill, icon_btn, Palette};
use crate::ui::icons::{icon_box, Icon, SIZE_MD};

pub fn view<'a>(app: &'a TucanoApp, p: Palette) -> Element<'a, Message> {
    let attention = app.attention_count();

    let mut top = column![
        rail_item(
            Icon::Layers,
            app.page == Page::Conversation && !app.fleet_open,
            Message::SetPage(Page::Conversation),
            p,
        ),
        attention_item(attention, p),
        rail_item(Icon::List, app.fleet_open, Message::ToggleFleet, p),
        rail_item(
            Icon::Clock,
            app.page == Page::Automations && !app.fleet_open,
            Message::SetPage(Page::Automations),
            p,
        ),
        rail_item(
            Icon::Sliders,
            app.page == Page::Customizations && !app.fleet_open,
            Message::SetPage(Page::Customizations),
            p,
        ),
        rail_item(
            Icon::Grid,
            app.page == Page::Plugins && !app.fleet_open,
            Message::SetPage(Page::Plugins),
            p,
        ),
        rail_item(Icon::Plus, false, Message::NewConversation, p),
    ]
    .spacing(6)
    .align_x(Alignment::Center);

    if app.shows_artifact_pane() {
        top = top.push(rail_item(Icon::PanelRight, true, Message::TogglePanel, p));
    } else if app.page == Page::Conversation {
        top = top.push(rail_item(Icon::PanelRight, false, Message::TogglePanel, p));
    }

    let bottom = column![
        rail_item(
            Icon::Settings,
            app.page == Page::Settings && !app.fleet_open,
            Message::SetPage(Page::Settings),
            p,
        ),
    ]
    .spacing(6)
    .align_x(Alignment::Center);

    container(
        column![top, vertical_space(), bottom]
            .padding([8, 0])
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(40.0))
    .height(Length::Fill)
    .style(fill(p.shell_frame))
    .into()
}

fn rail_item<'a>(kind: Icon, active: bool, msg: Message, p: Palette) -> Element<'a, Message> {
    let fg = if active { p.text } else { p.muted };
    let indicator_color = if active {
        p.accent
    } else {
        Color::TRANSPARENT
    };

    let btn = button(icon_box(kind, SIZE_MD, 30.0, fg))
        .padding(0)
        .style(icon_btn(p))
        .on_press(msg);

    let indicator = container(horizontal_space())
        .width(2)
        .height(16)
        .style(fill(indicator_color));

    stack![
        container(btn)
            .width(Length::Fill)
            .height(30)
            .center_x(Length::Fill)
            .center_y(30),
        container(indicator)
            .width(Length::Fill)
            .height(30)
            .align_x(iced::alignment::Horizontal::Left)
            .align_y(Alignment::Center),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(30.0))
    .into()
}

fn attention_item<'a>(count: usize, p: Palette) -> Element<'a, Message> {
    let active = count > 0;
    let base = rail_item(
        Icon::Bell,
        false,
        Message::JumpToNextAttention,
        if active {
            Palette {
                muted: p.text,
                ..p
            }
        } else {
            p
        },
    );

    if !active {
        return base;
    }

    let dot = container(horizontal_space())
        .width(7)
        .height(7)
        .style(chip(p.accent, 999.0));

    stack![
        base,
        container(dot)
            .width(Length::Fill)
            .height(30)
            .padding([4, 9])
            .align_x(iced::alignment::Horizontal::Right)
            .align_y(iced::alignment::Vertical::Top),
    ]
    .width(Length::Fill)
    .height(Length::Fixed(30.0))
    .into()
}
