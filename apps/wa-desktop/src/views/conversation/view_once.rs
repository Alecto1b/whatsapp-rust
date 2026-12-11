use super::super::spinner;
use super::upload_state;
use crate::model::{MediaAttachment, MediaKind, ReceiptStatus, ThemeMode, UiMessage};
use crate::state::Message;
use crate::state::media_send::can_retry_media;
use crate::theme::{Icon, UI_FONT, icon, palette, spacing, typography};
use iced::font::{Font, Style};
use iced::widget::{column, container, row, space, text};
use iced::{Alignment, Element, Length};

const ICON_SIZE: f32 = 24.0;
const SPINNER_SIZE: f32 = 18.0;
const ICON_GAP: f32 = 4.0;
/// WA Web keeps a view once bubble at least 170 wide; the time takes the rest.
const LABEL_MIN_WIDTH: f32 = 100.0;

pub(super) fn is_view_once(attachment: &MediaAttachment) -> bool {
    attachment.view_once && matches!(attachment.kind, MediaKind::Image | MediaKind::Video)
}

/// The sender never sees the media again: the bubble names it, then says
/// "Opened" once the recipient played it.
pub(super) fn card<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    spinner_frame: u8,
) -> Element<'a, Message> {
    let p = palette(mode);
    let opened = msg.receipt == ReceiptStatus::Played;
    let label = match (opened, attachment.kind) {
        (true, _) => "Opened",
        (false, MediaKind::Video) => "Video",
        (false, _) => "Photo",
    };
    let label_color = if opened {
        p.text_secondary
    } else {
        p.text_primary
    };
    let uploading = msg.from_me && msg.receipt == ReceiptStatus::Pending;
    let mark: Element<'a, Message> = if uploading {
        container(spinner::ring(p.text_secondary, SPINNER_SIZE, spinner_frame))
            .center(Length::Fixed(ICON_SIZE))
            .into()
    } else {
        let glyph = if opened {
            Icon::ViewOnceOpened
        } else {
            Icon::ViewOnce
        };
        icon(glyph, ICON_SIZE, p.text_secondary).into()
    };
    let label = text(label)
        .size(typography::MESSAGE_BODY)
        .color(label_color)
        .font(Font {
            style: if opened { Style::Italic } else { Style::Normal },
            ..UI_FONT
        });
    let line = row![mark, label]
        .spacing(ICON_GAP)
        .align_y(Alignment::Center);
    let body = column![space().width(Length::Fixed(LABEL_MIN_WIDTH)), line];
    if msg.receipt == ReceiptStatus::Failed && can_retry_media(msg) {
        return body
            .push(upload_state::retry(msg))
            .spacing(spacing::SM)
            .into();
    }
    body.into()
}
