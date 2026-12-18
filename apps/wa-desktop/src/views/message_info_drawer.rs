use super::avatar::{AvatarSubject, avatar};
use super::conversation::message_preview;
use super::spinner::ring;
use super::{FONT_MEDIUM, header_button};
use crate::backend::api::MessageInfo;
use crate::model::{ChatId, ReceiptStatus, RecipientReceipt, RightDrawerMode};
use crate::state::message_info::{InfoSection, InfoState, group_sections, is_playable, time_of};
use crate::state::{AppState, Message};
use crate::theme::{Icon, WaPalette, icon, layout, palette, spacing, styles, typography};
use crate::timefmt;
use iced::widget::{Column, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding};

const STEP_ICON: f32 = 18.0;
const PERSON_AVATAR: f32 = 40.0;
const SPINNER_SIZE: f32 = 50.0;
const PREVIEW_WIDTH: f32 = 330.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let header = container(
        row![
            header_button(Icon::Close, p.text_secondary)
                .style(styles::icon_button(mode))
                .on_press(Message::ToggleRightDrawer(RightDrawerMode::Closed)),
            text("Message info")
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

    let Some((open, message)) = state.open_message_info() else {
        return header.into();
    };
    let preview: Element<'_, Message> = match message {
        Some(message) => {
            let backdrop = p.wallpaper_bg;
            container(message_preview(state, message, PREVIEW_WIDTH))
                .width(Length::Fill)
                .padding(Padding::from([spacing::LG, spacing::MD]))
                .style(move |_| container::Style {
                    background: Some(backdrop.into()),
                    ..container::Style::default()
                })
                .into()
        }
        None => space().into(),
    };
    let playable = message.is_some_and(is_playable);
    let details: Element<'_, Message> = match &open.info {
        InfoState::Loading => container(ring(p.accent, SPINNER_SIZE, state.spinner_frame))
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(spacing::XL)
            .into(),
        InfoState::Failed => space().into(),
        InfoState::Ready(info) if open.chat_id.is_group() => group_view(state, p, info, playable),
        InfoState::Ready(info) => contact_view(p, info, playable),
    };

    column![
        header,
        scrollable(column![preview, details].width(Length::Fill))
            .direction(styles::thin_scrollbar())
            .height(Length::Fill),
    ]
    .into()
}

fn step_title(step: ReceiptStatus, playable: bool, group: bool) -> &'static str {
    match (step, playable, group) {
        (ReceiptStatus::Played, _, false) => "Played",
        (ReceiptStatus::Played, _, true) => "Played by",
        (ReceiptStatus::Read, true, false) => "Seen",
        (ReceiptStatus::Read, true, true) => "Seen by",
        (ReceiptStatus::Read, false, false) => "Read",
        (ReceiptStatus::Read, false, true) => "Read by",
        (_, _, false) => "Delivered",
        (_, _, true) => "Delivered to",
    }
}

fn step_icon<'a>(p: &WaPalette, step: ReceiptStatus) -> Element<'a, Message> {
    let (kind, color) = match step {
        ReceiptStatus::Played => (Icon::Mic, p.tick_read),
        ReceiptStatus::Read => (Icon::CheckDouble, p.tick_read),
        _ => (Icon::CheckDouble, p.text_secondary),
    };
    icon(kind, STEP_ICON, color).into()
}

fn when(at: Option<i64>) -> String {
    at.map_or_else(
        || "-".to_string(),
        |at| {
            timefmt::date_and_time(
                timefmt::wall_clock(at),
                timefmt::wall_clock(wacore::time::now_secs()),
            )
        },
    )
}

fn heading<'a>(p: &WaPalette, step: ReceiptStatus, playable: bool) -> Element<'a, Message> {
    row![
        step_icon(p, step),
        text(step_title(step, playable, true))
            .size(typography::MESSAGE_BODY)
            .color(p.text_primary),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .into()
}

fn contact_view<'a>(p: &WaPalette, info: &'a MessageInfo, playable: bool) -> Element<'a, Message> {
    let receipt = info.receipts.first();
    let steps: &[ReceiptStatus] = if playable {
        &[
            ReceiptStatus::Played,
            ReceiptStatus::Read,
            ReceiptStatus::Delivered,
        ]
    } else {
        &[ReceiptStatus::Read, ReceiptStatus::Delivered]
    };
    let cells = steps.iter().map(|step| {
        let at = receipt.and_then(|receipt: &RecipientReceipt| time_of(receipt, *step));
        column![
            row![
                step_icon(p, *step),
                text(step_title(*step, playable, false))
                    .size(typography::CHAT_TITLE)
                    .color(p.text_primary),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
            text(when(at))
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XXS)
        .into()
    });
    Column::with_children(cells)
        .spacing(spacing::LG)
        .padding(Padding::from([spacing::LG, spacing::XL]))
        .width(Length::Fill)
        .into()
}

fn group_view<'a>(
    state: &'a AppState,
    p: &WaPalette,
    info: &'a MessageInfo,
    playable: bool,
) -> Element<'a, Message> {
    let sections = group_sections(info, playable)
        .into_iter()
        .map(|section| group_section(state, p, section, playable));
    Column::with_children(sections)
        .spacing(spacing::MD)
        .width(Length::Fill)
        .into()
}

fn group_section<'a>(
    state: &'a AppState,
    p: &WaPalette,
    section: InfoSection<'a>,
    playable: bool,
) -> Element<'a, Message> {
    let people = section
        .people
        .iter()
        .map(|(person, at)| person_row(state, p, person, *at));
    let footer = (section.remaining > 0).then(|| {
        let remaining = if section.remaining == 1 {
            "1 remaining".to_string()
        } else {
            format!("{} remaining", section.remaining)
        };
        text(remaining)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .into()
    });
    let rows = std::iter::once(heading(p, section.step, playable))
        .chain(people)
        .chain(footer);
    container(Column::with_children(rows).spacing(spacing::MD))
        .width(Length::Fill)
        .padding(Padding::from([spacing::LG, spacing::XL]))
        .style(styles::surface_panel(state.theme_mode))
        .into()
}

fn person_row<'a>(
    state: &'a AppState,
    p: &WaPalette,
    person: &ChatId,
    at: Option<i64>,
) -> Element<'a, Message> {
    let photo = state.photo_of(person.as_str());
    row![
        avatar(
            state.theme_mode,
            AvatarSubject::Person,
            photo,
            PERSON_AVATAR
        ),
        column![
            text(person_name(state, person))
                .size(typography::CHAT_TITLE)
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::None),
            text(when(at))
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .into()
}

fn person_name(state: &AppState, person: &ChatId) -> String {
    let member = state
        .active_details
        .iter()
        .flat_map(|details| details.participants.iter())
        .find(|member| member.jid.as_ref() == person.as_str())
        .map(|member| member.display_name.to_string());
    let chat = || {
        state
            .chats
            .iter()
            .find(|chat| &chat.id == person)
            .map(|chat| chat.title.to_string())
    };
    member.or_else(chat).unwrap_or_else(|| {
        let user = person.as_str().split('@').next().unwrap_or_default();
        if user.bytes().all(|b| b.is_ascii_digit()) {
            crate::phone::format_digits(user)
        } else {
            user.to_string()
        }
    })
}
