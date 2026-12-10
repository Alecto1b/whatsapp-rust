//! Who viewed your own status: the count under it, and the list it opens.

use super::FONT_MEDIUM;
use super::avatar::{AvatarSubject, avatar};
use super::overlays::dialog_header;
use crate::backend::api::{StatusViewer, StatusViewers};
use crate::model::Popup;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use crate::timefmt;
use iced::widget::{button, column, container, mouse_area, opaque, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

pub const STATUS_VIEWERS_COUNTER_ID: &str = "status-viewers-counter";
const LIST_WIDTH: f32 = 400.0;
const MAX_LIST_HEIGHT: f32 = 441.0;
const EMPTY_HEIGHT: f32 = 100.0;
const ROW_HEIGHT: f32 = 72.0;
const AVATAR_SIZE: f32 = 52.0;

const NO_VIEWS: &str = "No views yet";
const RECEIPTS_OFF: &str =
    "Can't see views because you disabled Read receipts in Settings > Account > Privacy";

/// The eye under your own status. It carries no number while read receipts are off.
pub fn counter<'a>(state: &'a AppState) -> Option<Element<'a, Message>> {
    let (kind, total) = match state.status_viewers.as_ref()? {
        StatusViewers::ReadReceiptsOff => (Icon::VisibilityOff, None),
        StatusViewers::Seen(views) => (Icon::Visibility, Some(views.total)),
    };
    let face = row![icon(kind, 20.0, Color::WHITE)]
        .push(total.map(|total| {
            text(total.to_string())
                .size(typography::CHAT_TITLE)
                .color(Color::WHITE)
        }))
        .spacing(spacing::SM)
        .align_y(Alignment::Center);
    let open = button(face)
        .padding(Padding::from([spacing::SM, spacing::LG]))
        .style(styles::icon_button(state.theme_mode))
        .on_press(Message::TogglePopup(Popup::StatusViewers));
    Some(
        container(container(open).id(STATUS_VIEWERS_COUNTER_ID))
            .center_x(Length::Fill)
            .into(),
    )
}

pub fn layer<'a>(state: &'a AppState) -> Option<Element<'a, Message>> {
    if state.popup != Popup::StatusViewers {
        return None;
    }
    let mode = state.theme_mode;
    let p = palette(mode);
    let viewers = state.status_viewers.as_ref()?;
    let note = |words: &'static str| -> Element<'a, Message> {
        container(
            text(words)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary)
                .align_x(Alignment::Center),
        )
        .padding(Padding::from([0.0, spacing::XL]))
        .center_x(Length::Fill)
        .center_y(Length::Fixed(EMPTY_HEIGHT))
        .into()
    };
    let (title, body) = match viewers {
        StatusViewers::ReadReceiptsOff => ("Views not available".to_string(), note(RECEIPTS_OFF)),
        StatusViewers::Seen(views) => {
            let title = format!("Viewed by {}", views.listed.len());
            if views.listed.is_empty() {
                (title, note(NO_VIEWS))
            } else {
                let height = (views.listed.len() as f32 * ROW_HEIGHT).min(MAX_LIST_HEIGHT);
                let rows = column(views.listed.iter().map(|viewer| viewer_row(state, viewer)));
                let list = scrollable(rows)
                    .direction(styles::thin_scrollbar())
                    .style(styles::scrollbar(mode))
                    .height(Length::Fixed(height));
                (title, list.into())
            }
        }
    };
    let header = container(dialog_header(mode, title, Message::ClosePopup))
        .padding(Padding::from([spacing::SM, spacing::MD]));
    let card = container(column![header, body])
        .width(Length::Fixed(LIST_WIDTH))
        .padding(Padding::from([spacing::XS, 0.0]))
        .style(styles::context_menu(mode));

    Some(opaque(
        mouse_area(container(opaque(card)).center(Length::Fill)).on_press(Message::ClosePopup),
    ))
}

fn viewer_row<'a>(state: &'a AppState, viewer: &'a StatusViewer) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let when = timefmt::relative_date_and_time(
        timefmt::wall_clock(viewer.viewed_at),
        timefmt::wall_clock(wacore::time::now_secs()),
    );
    let secondary = |words: String| {
        text(words)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
    };
    let detail = row![secondary(when), space::horizontal()].push(
        viewer
            .push_name
            .as_deref()
            .map(|name| secondary(format!("~ {name}"))),
    );
    let label = column![
        text(viewer.name.as_str())
            .size(typography::CHAT_TITLE)
            .font(FONT_MEDIUM)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced),
        detail,
    ]
    .spacing(spacing::XXS)
    .width(Length::Fill);
    row![
        avatar(
            mode,
            AvatarSubject::Person,
            state.photo_of(&viewer.jid),
            AVATAR_SIZE
        ),
        label,
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .padding(Padding::from([0.0, spacing::LG]))
    .height(Length::Fixed(ROW_HEIGHT))
    .into()
}
