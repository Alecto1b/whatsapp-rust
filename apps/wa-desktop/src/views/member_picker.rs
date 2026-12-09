//! WhatsApp Web's "Add group members" list: chips for the picked people above a searchable,
//! checkable contact list, with a round button that moves on.

use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::overlays::check_indicator;
use super::{FONT_BOLD, FONT_MEDIUM, header_button};
use crate::model::ThemeMode;
use crate::state::groups::{GroupAction, MemberPicker};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{Row, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use std::sync::Arc;

const CHIP_AVATAR: f32 = 26.0;
const ROUND_BUTTON: f32 = 48.0;

pub(super) struct PickerScreen<'a> {
    pub title: &'static str,
    pub back: Message,
    pub picker: &'a MemberPicker,
    pub already_in: &'a [Arc<str>],
    pub next: (Icon, Message),
}

pub(super) fn back_header<'a>(
    mode: ThemeMode,
    back: Message,
    title: &'static str,
) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        row![
            header_button(Icon::Back, p.text_primary)
                .style(styles::icon_button(mode))
                .on_press(back),
            text(title)
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::LG]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode))
    .into()
}

/// The round accent button WhatsApp Web floats at the bottom of a group drawer step.
pub(super) fn round_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        button(
            container(icon(kind, 24.0, p.on_accent))
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(ROUND_BUTTON))
        .height(Length::Fixed(ROUND_BUTTON))
        .padding(0)
        .style(styles::send_button(mode))
        .on_press_maybe(on_press),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::XL, 0.0]))
    .center_x(Length::Fill)
    .into()
}

pub(super) fn view<'a>(state: &'a AppState, screen: PickerScreen<'a>) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let picker = screen.picker;

    let chips = Row::with_children(picker.picked.iter().map(|member| {
        button(
            row![
                avatar(
                    mode,
                    member
                        .name
                        .chars()
                        .next()
                        .map_or(AvatarSubject::Person, |letter| {
                            AvatarSubject::Initial {
                                letter,
                                color_idx: member.id.avatar_color_index(),
                            }
                        }),
                    state.photo_of(member.id.as_str()),
                    CHIP_AVATAR,
                ),
                text(member.name.as_ref())
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_primary)
                    .shaping(text::Shaping::Advanced),
                icon(Icon::Close, 14.0, p.text_secondary),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([2.0, spacing::SM]).left(2.0))
        .style(styles::filter_chip(mode, false))
        .on_press(Message::Groups(GroupAction::TogglePick(
            member.id.clone(),
            Arc::clone(&member.name),
        )))
        .into()
    }))
    .spacing(spacing::SM)
    .wrap()
    .vertical_spacing(spacing::SM);

    let search = text_input("Search name or number", &picker.query)
        .on_input(|query| Message::Groups(GroupAction::PickerQuery(query)))
        .size(typography::CHAT_PREVIEW)
        .padding(Padding::from([9.0, spacing::LG]))
        .style(styles::search_input(mode));
    let top = container(column![chips, search].spacing(spacing::MD))
        .padding(Padding::from([spacing::MD, spacing::LG]));

    let rows: Vec<Element<'a, Message>> = state
        .people_matching(&picker.query)
        .into_iter()
        .filter(|chat| {
            !screen
                .already_in
                .iter()
                .any(|jid| jid.as_ref() == chat.id.as_str())
        })
        .map(|chat| {
            let picked = picker.is_picked(&chat.id);
            button(
                row![
                    avatar(
                        mode,
                        AvatarSubject::of_summary(&chat),
                        state.photo_of(chat.id.as_str()),
                        layout::AVATAR_ROW,
                    ),
                    ellipsis(&chat.title, typography::CHAT_TITLE, p.text_primary).font(FONT_MEDIUM),
                    check_indicator(mode, picked, false),
                ]
                .spacing(spacing::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([spacing::SM, spacing::MD]))
            .style(styles::chat_row(mode, false))
            .on_press(Message::Groups(GroupAction::TogglePick(
                chat.id.clone(),
                Arc::clone(&chat.title),
            )))
            .into()
        })
        .collect();
    let list: Element<'a, Message> = if rows.is_empty() {
        container(
            text("No contacts found")
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(spacing::XL)
        .center_x(Length::Fill)
        .into()
    } else {
        scrollable(
            column(rows)
                .padding(Padding::from([0.0, spacing::SM]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .into()
    };

    let (next_icon, next) = screen.next;
    let next = (!picker.picked.is_empty()).then(|| round_button(mode, next_icon, Some(next)));
    column![back_header(mode, screen.back, screen.title), top, list]
        .push(next)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
