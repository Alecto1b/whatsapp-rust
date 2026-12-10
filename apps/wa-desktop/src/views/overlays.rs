//! Layers drawn above the shell: status viewer, confirmations and toasts.

use super::avatar::{AvatarSubject, avatar};
use super::menus::{self, MenuEntry};
use super::popover::{Anchor, popover};
use super::{FONT_BOLD, FONT_MEDIUM, format_chat_timestamp, status_viewers};
use crate::model::{Confirmation, Popup, StatusItem, ThemeMode};
use crate::state::hidden_statuses::StatusHideAction;
use crate::state::own_status::OwnStatusAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, radius, spacing, styles, typography};
use iced::alignment::{Horizontal, Vertical};
use iced::border::{self, Border};
use iced::widget::{Button, button, column, container, opaque, row, space, text, text_input};
use iced::{Alignment, Background, Color, Element, Length, Padding};
use std::sync::Arc;

const VIEWER_BACKDROP: Color = Color::from_rgb(0.04, 0.04, 0.05);
const STATUS_COLUMN_WIDTH: f32 = 460.0;
const DIALOG_WIDTH: f32 = 420.0;
const PROGRESS_STEPS: u16 = 1000;
const CHECK_SIZE: f32 = 20.0;

pub(super) fn viewer_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let tint = if on_press.is_some() {
        Color::WHITE
    } else {
        Color::TRANSPARENT
    };
    button(icon(kind, 22.0, tint))
        .padding(spacing::SM)
        .style(styles::icon_button(mode))
        .on_press_maybe(on_press)
        .into()
}

pub(super) fn progress_bar<'a>(progress: f32) -> Element<'a, Message> {
    let filled = (progress.clamp(0.0, 1.0) * f32::from(PROGRESS_STEPS)) as u16;
    let segment = |portion: u16, alpha: f32| {
        (portion > 0).then(|| {
            container(space())
                .width(Length::FillPortion(portion))
                .height(Length::Fixed(3.0))
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(1.0, 1.0, 1.0, alpha))),
                    ..Default::default()
                })
        })
    };
    row![]
        .push(segment(filled, 1.0))
        .push(segment(PROGRESS_STEPS - filled, 0.3))
        .width(Length::Fill)
        .into()
}

pub fn status_viewer<'a>(state: &'a AppState, status: &'a StatusItem) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let now_ts = wacore::time::now_secs();
    let channel = |shift: u32| ((status.bg_color_hex >> shift) & 0xFF) as f32 / 255.0;
    let background = Color::from_rgb(channel(16), channel(8), channel(0));

    let header = row![
        avatar(
            mode,
            AvatarSubject::Person,
            state.photo_of(&status.author_jid),
            layout::AVATAR_HEADER
        ),
        column![
            text(status.author_name.as_ref())
                .size(typography::SECTION_TITLE)
                .font(FONT_MEDIUM)
                .color(Color::WHITE)
                .shaping(text::Shaping::Advanced),
            text(format_chat_timestamp(status.timestamp, now_ts))
                .size(typography::CHAT_TIME)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.7)),
        ]
        .spacing(spacing::XXS),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let story = container(
        text(&status.text_preview)
            .size(26.0)
            .color(Color::WHITE)
            .align_x(Horizontal::Center)
            .shaping(text::Shaping::Advanced),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(spacing::XXL)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(background)),
        border: border::rounded(radius::CARD),
        ..Default::default()
    });

    let reply = state.can_reply_to_status(status).then(|| {
        let send = (!state.status_reply.trim().is_empty()).then_some(Message::SendStatusReply);
        row![
            text_input("Type a reply…", &state.status_reply)
                .on_input(Message::StatusReplyChanged)
                .on_submit_maybe(send.clone())
                .padding(Padding::from([spacing::SM, spacing::LG]))
                .size(typography::COMPOSER)
                .style(styles::composer_input(ThemeMode::Dark)),
            round_action(ThemeMode::Dark, Icon::Send, send),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
    });

    let center = column![progress_bar(state.status_progress()), header, story]
        .push(reply)
        .push(status_viewers::counter(state))
        .spacing(spacing::MD)
        .width(Length::Fixed(STATUS_COLUMN_WIDTH))
        .height(Length::Fill);

    let neighbour = |step: isize| state.adjacent_status(step).map(Message::SelectStatus);
    let stage = row![
        viewer_button(mode, Icon::Back, neighbour(-1)),
        center,
        viewer_button(mode, Icon::ChevronRight, neighbour(1)),
    ]
    .spacing(spacing::XL)
    .align_y(Alignment::Center)
    .height(Length::Fill);

    let close = container(
        row![]
            .push(status_menu(state, status))
            .push(viewer_button(
                mode,
                Icon::Close,
                Some(Message::CloseStatusViewer),
            ))
            .spacing(spacing::XS),
    )
    .width(Length::Fill)
    .align_x(Horizontal::Right);

    full_screen(
        column![close, stage]
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .height(Length::Fill),
    )
}

/// WA Web's status player menu: Delete on your own status, Hide or Unhide on someone else's.
fn status_menu<'a>(state: &'a AppState, status: &'a StatusItem) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let author = Arc::clone(&status.author_jid);
    let entry = if state.can_delete_status(status) {
        MenuEntry::new(
            Icon::Trash,
            "Delete",
            Message::OwnStatus(OwnStatusAction::AskDelete(Arc::clone(&status.id))),
        )
        .danger()
    } else if state.is_status_hidden(&author) {
        MenuEntry::new(
            Icon::Visibility,
            "Unhide",
            Message::StatusHide(StatusHideAction::Unhide(author)),
        )
    } else {
        MenuEntry::new(
            Icon::VisibilityOff,
            "Hide",
            Message::StatusHide(StatusHideAction::Ask(author)),
        )
    };
    let open = state.popup == Popup::StatusMenu;
    popover(
        viewer_button(
            mode,
            Icon::MoreVert,
            Some(Message::TogglePopup(Popup::StatusMenu)),
        ),
        open.then(|| menus::menu_panel(mode, vec![entry], state.motion.menu())),
        Anchor::BelowRight,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu())
    .into()
}

fn full_screen<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    opaque(
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(spacing::LG)
            .style(|_theme| container::Style {
                background: Some(Background::Color(VIEWER_BACKDROP)),
                ..Default::default()
            }),
    )
}

struct ConfirmCopy {
    title: String,
    body: String,
    action: &'static str,
}

fn confirm_copy(state: &AppState, confirmation: &Confirmation) -> ConfirmCopy {
    let title_of = |id| {
        state
            .chats
            .iter()
            .find(|chat| &chat.id == id)
            .map_or("this chat", |chat| chat.title.as_ref())
    };
    match confirmation {
        Confirmation::ClearChat(_) => ConfirmCopy {
            title: "Clear this chat?".to_string(),
            body: "All messages in this chat will be removed. This can't be undone.".to_string(),
            action: "Clear chat",
        },
        Confirmation::DeleteChat(id) => ConfirmCopy {
            title: format!("Delete chat with {}?", title_of(id)),
            body: "The chat and its messages will be removed. This can't be undone.".to_string(),
            action: "Delete chat",
        },
        Confirmation::BlockChat(id) => ConfirmCopy {
            title: format!("Block {}?", title_of(id)),
            body: "Blocked contacts can no longer send you messages.".to_string(),
            action: "Block",
        },
        Confirmation::LeaveGroup(id) => ConfirmCopy {
            title: format!("Exit \"{}\" group?", title_of(id)),
            body: "You will stop receiving messages from this group.".to_string(),
            action: "Exit group",
        },
        Confirmation::DeleteList(id) => ConfirmCopy {
            title: format!(
                "Delete \"{}\"?",
                state
                    .library
                    .lists
                    .iter()
                    .find(|list| list.id == *id)
                    .map_or("this list", |list| list.name.as_str())
            ),
            body: "The chats in this list won't be deleted.".to_string(),
            action: "Delete",
        },
        Confirmation::DeleteStatus(_) => ConfirmCopy {
            title: "Delete 1 status update".to_string(),
            body:
                "Delete this status update? It will also be deleted for everyone who received it."
                    .to_string(),
            action: "Delete",
        },
        Confirmation::HideStatus(author) => {
            let name = state
                .statuses
                .iter()
                .find(|status| status.author_jid == *author)
                .map_or("this contact", |status| status.author_name.as_ref());
            ConfirmCopy {
                title: format!("Hide {name}'s statuses?"),
                body: format!(
                    "New status updates from {name} won't appear at the top of the status list anymore."
                ),
                action: "Hide",
            }
        }
        Confirmation::Logout => ConfirmCopy {
            title: "Log out?".to_string(),
            body: "You will need to link this device again to use it.".to_string(),
            action: "Log out",
        },
    }
}

pub fn confirm_dialog<'a>(state: &AppState, confirmation: &Confirmation) -> Element<'a, Message> {
    let copy = confirm_copy(state, confirmation);
    confirm_card(
        state.theme_mode,
        copy.title,
        copy.body,
        Message::CancelConfirm,
        (copy.action, Message::Confirm),
    )
}

pub fn confirm_card<'a>(
    mode: ThemeMode,
    title: String,
    body: impl text::IntoFragment<'a>,
    cancel: Message,
    (action_label, action): (&'static str, Message),
) -> Element<'a, Message> {
    let p = palette(mode);
    let buttons = row![
        space::horizontal(),
        pill_button("Cancel")
            .style(styles::secondary_pill_button(mode))
            .on_press(cancel),
        pill_button(action_label)
            .style(styles::primary_pill_button(mode))
            .on_press(action),
    ]
    .spacing(spacing::SM)
    .width(Length::Fill);

    modal(
        mode,
        DIALOG_WIDTH,
        column![
            text(title)
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced),
            text(body)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
            buttons,
        ]
        .spacing(spacing::LG),
    )
}

pub fn pill_button<'a>(label: &'static str) -> Button<'a, Message> {
    button(text(label).size(typography::CHAT_PREVIEW).font(FONT_MEDIUM))
        .padding(Padding::from([9.0, spacing::XL]))
}

/// A card centred in a layer that blocks the pointer from everything below. The root view
/// draws the scrim behind it.
pub fn modal<'a>(
    mode: ThemeMode,
    width: f32,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let card = container(content)
        .width(Length::Fill)
        .max_width(width)
        .padding(spacing::XL)
        .style(styles::context_menu(mode));

    opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(spacing::LG)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
}

pub fn dialog_header<'a>(
    mode: ThemeMode,
    title: impl text::IntoFragment<'a>,
    on_close: Message,
) -> Element<'a, Message> {
    row![
        button(icon(Icon::Close, 20.0, palette(mode).text_secondary))
            .padding(spacing::SM)
            .style(styles::icon_button(mode))
            .on_press(on_close),
        text(title)
            .size(typography::HERO_NAME)
            .font(FONT_MEDIUM)
            .color(palette(mode).text_primary),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .into()
}

pub fn round_action<'a>(
    mode: ThemeMode,
    kind: Icon,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let tint = if on_press.is_some() {
        p.on_accent
    } else {
        p.text_disabled
    };
    button(
        container(icon(kind, 18.0, tint))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(layout::HEADER_BUTTON))
    .height(Length::Fixed(layout::HEADER_BUTTON))
    .padding(0)
    .style(styles::send_button(mode))
    .on_press_maybe(on_press)
    .into()
}

pub fn check_indicator<'a>(mode: ThemeMode, checked: bool, round: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let corner = if round { radius::PILL } else { radius::XS };
    let mark: Element<'a, Message> = if checked {
        icon(Icon::CheckSingle, 14.0, p.on_accent).into()
    } else {
        space().into()
    };
    container(mark)
        .width(Length::Fixed(CHECK_SIZE))
        .height(Length::Fixed(CHECK_SIZE))
        .center_x(Length::Fixed(CHECK_SIZE))
        .center_y(Length::Fixed(CHECK_SIZE))
        .style(move |_theme| container::Style {
            background: checked.then_some(Background::Color(p.accent)),
            border: Border {
                color: if checked { p.accent } else { p.text_secondary },
                width: 1.5,
                radius: corner.into(),
            },
            ..Default::default()
        })
        .into()
}

pub fn toast<'a>(mode: ThemeMode, message: &'a str) -> Element<'a, Message> {
    let p = palette(mode);
    let banner = opaque(
        container(
            row![
                text(message)
                    .size(typography::CHAT_PREVIEW)
                    .color(p.danger)
                    .width(Length::Shrink),
                button(icon(Icon::Close, 14.0, p.danger))
                    .padding(spacing::XS)
                    .style(styles::danger_row_button(mode))
                    .on_press(Message::DismissToast),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .style(styles::toast_error(mode)),
    );

    container(banner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(spacing::XL)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Bottom)
        .into()
}
