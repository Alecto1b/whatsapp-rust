use super::spinner::ring;
use super::{FONT_MEDIUM, header_button};
use crate::backend::api::DisappearingTimer;
use crate::model::RightDrawerMode;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{column, container, radio, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

const PICK_ORDER: [DisappearingTimer; 4] = [
    DisappearingTimer::Day,
    DisappearingTimer::Week,
    DisappearingTimer::NinetyDays,
    DisappearingTimer::Off,
];
const ILLUSTRATION_SIZE: f32 = 96.0;
const PENDING_RING: f32 = 18.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let current = state.active_chat_timer();
    let pending = state.pending_chat_timer();
    let can_change = state.can_change_chat_timer();

    let header = container(
        row![
            header_button(Icon::Back, p.text_secondary)
                .style(styles::icon_button(mode))
                .on_press(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo)),
            text("Disappearing messages")
                .size(typography::CONV_HEADER_TITLE)
                .font(FONT_MEDIUM)
                .color(p.text_primary),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));

    let intro = column![
        container(icon(Icon::Clock, ILLUSTRATION_SIZE, p.accent))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(Padding::from([spacing::XL, 0.0])),
        text("Make messages in this chat disappear")
            .size(typography::SECTION_TITLE)
            .font(FONT_MEDIUM)
            .color(p.text_primary),
        text(format!(
            "For more privacy and storage, all new messages will disappear from this chat \
             for everyone after the selected duration, except when kept. {}",
            if can_change {
                "Anyone in the chat can change this setting."
            } else {
                "Only admins can change this setting."
            }
        ))
        .size(typography::CHAT_PREVIEW)
        .color(p.text_secondary),
    ]
    .spacing(spacing::SM);

    let options: Option<Element<'_, Message>> = match (&state.active_chat_id, can_change, pending) {
        (Some(_), _, Some(timer)) => Some(
            container(
                row![
                    text(format!("{} (pending)", timer.label()))
                        .size(typography::MESSAGE_BODY)
                        .color(p.text_primary),
                    ring(p.accent, PENDING_RING, state.spinner_frame)
                ]
                .spacing(spacing::LG)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([spacing::MD, 0.0]))
            .into(),
        ),
        (Some(chat_id), true, None) => Some(
            column(PICK_ORDER.into_iter().map(|timer| {
                let chat_id = chat_id.clone();
                let choice = radio(timer.label(), timer, current, move |picked| {
                    Message::SetChatTimer(chat_id.clone(), picked)
                })
                .size(20.0)
                .spacing(spacing::LG)
                .text_size(typography::MESSAGE_BODY)
                .width(Length::Fill)
                .style(styles::radio(mode));
                container(choice)
                    .padding(Padding::from([spacing::MD, 0.0]))
                    .into()
            }))
            .into(),
        ),
        (Some(_), false, None) => Some(
            container(
                text(current.unwrap_or(DisappearingTimer::Off).label())
                    .size(typography::MESSAGE_BODY)
                    .color(p.text_primary),
            )
            .padding(Padding::from([spacing::MD, 0.0]))
            .into(),
        ),
        (None, _, _) => None,
    };

    let body = column![
        intro,
        text("Message timer")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
    ]
    .push(options)
    .spacing(spacing::LG)
    .padding(Padding::from([spacing::MD, spacing::XL]));

    column![header, scrollable(body).height(Length::Fill)]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
