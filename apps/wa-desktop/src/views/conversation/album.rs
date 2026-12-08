//! Runs of photos and videos drawn as one 2x2 grid, as in WA Web's
//! `WAWebMessageListAlbums` and `WAWebMediaAlbumGrid`.

use super::upload_state;
use super::visual_media::{FrameSize, SHADE, photo_frame, shaded_meta, video_frame};
use crate::model::{MediaKind, MessageContent, ThemeMode, UiMessage};
use crate::state::Message;
use crate::theme::layout::MEDIA_FRAME_WIDTH;
use crate::timefmt;
use iced::widget::{column, container, row, space, stack, text};
use iced::{Background, Color, Element, Length};

/// WA Web only draws a run as an album from this many items.
pub(super) const ALBUM_MIN_SIZE: usize = 4;
const ALBUM_MAX_SIZE: usize = 102;
/// Items further apart than this start a new album.
const GROUPING_WINDOW_SECS: i64 = 600;
const GRID_COLUMNS: usize = 2;
const TILES: usize = 4;
const GAP: f32 = 3.0;
const OVERFLOW_TEXT_SIZE: f32 = 26.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AlbumSlot {
    Single,
    Starts(usize),
    Inside,
}

/// Where every message of the timeline falls: on its own, opening an album
/// of the given length, or inside one. `breaks_before` (the first unread
/// message) never joins the album before it.
pub(super) fn slots(messages: &[UiMessage], breaks_before: Option<&str>) -> Vec<AlbumSlot> {
    std::iter::successors(Some(0), |&start| {
        let next = start + span(messages, start, breaks_before);
        (next < messages.len()).then_some(next)
    })
    .take_while(|&start| start < messages.len())
    .flat_map(|start| {
        let len = span(messages, start, breaks_before);
        let first = if len > 1 {
            AlbumSlot::Starts(len)
        } else {
            AlbumSlot::Single
        };
        std::iter::once(first).chain(std::iter::repeat_n(AlbumSlot::Inside, len - 1))
    })
    .collect()
}

fn span(messages: &[UiMessage], start: usize, breaks_before: Option<&str>) -> usize {
    let Some(first) = messages.get(start) else {
        return 1;
    };
    if !is_album_item(first) {
        return 1;
    }
    let len = 1 + messages[start..]
        .windows(2)
        .take(ALBUM_MAX_SIZE - 1)
        .take_while(|pair| joins(&pair[0], &pair[1], breaks_before))
        .count();
    if len >= ALBUM_MIN_SIZE { len } else { 1 }
}

/// A photo or video without a caption or a quote, like WA Web's `getAsAlbumAsset`.
fn is_album_item(msg: &UiMessage) -> bool {
    let MessageContent::Media {
        attachment,
        caption,
    } = &msg.content
    else {
        return false;
    };
    matches!(attachment.kind, MediaKind::Image | MediaKind::Video)
        && caption
            .as_deref()
            .is_none_or(|caption| caption.trim().is_empty())
        && msg.quoted.is_none()
}

fn joins(previous: &UiMessage, next: &UiMessage, breaks_before: Option<&str>) -> bool {
    is_album_item(next)
        && breaks_before != Some(next.id.as_ref())
        && next.sender_jid == previous.sender_jid
        && next.from_me == previous.from_me
        && next.is_forwarded == previous.is_forwarded
        && next.timestamp - previous.timestamp <= GROUPING_WINDOW_SECS
        && timefmt::wall_clock(next.timestamp).date()
            == timefmt::wall_clock(previous.timestamp).date()
}

fn tile_size() -> FrameSize {
    let side = (MEDIA_FRAME_WIDTH - GAP) / GRID_COLUMNS as f32;
    FrameSize {
        width: side,
        height: side,
    }
}

/// The first four items in a square grid, the fourth counting the rest, with
/// the time of the last item over the bottom.
pub(super) fn body<'a>(
    mode: ThemeMode,
    items: &'a [UiMessage],
    spinner_frame: u8,
) -> Element<'a, Message> {
    let size = tile_size();
    let hidden = items.len().saturating_sub(TILES - 1);
    let mut tiles = items.iter().take(TILES).enumerate().map(|(index, msg)| {
        let tile = tile(mode, msg, size, spinner_frame);
        if index == TILES - 1 && items.len() > TILES {
            stack![tile, overflow(hidden, size)].into()
        } else {
            tile
        }
    });
    let top = row(tiles.by_ref().take(GRID_COLUMNS)).spacing(GAP);
    let grid = column![top, row(tiles).spacing(GAP)].spacing(GAP);
    let Some(last) = items.last() else {
        return grid.into();
    };
    let whole = FrameSize {
        width: MEDIA_FRAME_WIDTH,
        height: MEDIA_FRAME_WIDTH,
    };
    stack![grid, shaded_meta(mode, last, whole)].into()
}

fn tile<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    size: FrameSize,
    spinner_frame: u8,
) -> Element<'a, Message> {
    let MessageContent::Media { attachment, .. } = &msg.content else {
        return space().into();
    };
    let frame = match attachment.kind {
        MediaKind::Video => video_frame(mode, msg, attachment, size),
        _ => photo_frame(mode, msg, attachment, size),
    };
    upload_state::over_card(msg, attachment.kind, spinner_frame, frame)
}

fn overflow<'a>(hidden: usize, size: FrameSize) -> Element<'a, Message> {
    container(
        text(format!("+{hidden}"))
            .size(OVERFLOW_TEXT_SIZE)
            .color(Color::WHITE),
    )
    .center_x(Length::Fixed(size.width))
    .center_y(Length::Fixed(size.height))
    .style(|_theme| container::Style {
        background: Some(Background::Color(SHADE)),
        border: iced::border::rounded(6.0),
        ..Default::default()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::client_bridge::local_attachment;
    use crate::model::{ChatId, ReceiptStatus, SendAs};
    use std::path::Path;
    use std::sync::Arc;

    const START: i64 = 1_765_000_000;

    fn photo(id: &str, at: i64) -> UiMessage {
        UiMessage {
            id: Arc::from(id),
            chat_id: ChatId::from("15550100001@s.whatsapp.net"),
            sender_jid: Arc::from("15550100001@s.whatsapp.net"),
            sender_name: Arc::from("Maya Lin"),
            sender_color_idx: 1,
            from_me: false,
            timestamp: at,
            content: MessageContent::Media {
                attachment: Box::new(local_attachment(
                    Path::new("ridge.jpg"),
                    SendAs::Detect,
                    None,
                )),
                caption: None,
            },
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    fn photos(count: usize) -> Vec<UiMessage> {
        (0..count)
            .map(|n| photo(&format!("p{n}"), START + n as i64))
            .collect()
    }

    fn captioned(msg: UiMessage) -> UiMessage {
        let MessageContent::Media { attachment, .. } = msg.content else {
            return msg;
        };
        UiMessage {
            content: MessageContent::Media {
                attachment,
                caption: Some("the ridge".to_owned()),
            },
            ..msg
        }
    }

    #[test]
    fn four_photos_in_a_row_become_one_album_and_three_stay_single() {
        use AlbumSlot::{Inside, Single, Starts};
        assert_eq!(
            slots(&photos(4), None),
            vec![Starts(4), Inside, Inside, Inside]
        );
        assert_eq!(slots(&photos(3), None), vec![Single, Single, Single]);
    }

    #[test]
    fn a_caption_a_gap_a_new_sender_or_the_unread_line_ends_an_album() {
        use AlbumSlot::{Inside, Single, Starts};
        let with_caption: Vec<UiMessage> = photos(5)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| if n == 2 { captioned(msg) } else { msg })
            .collect();
        assert_eq!(slots(&with_caption, None), vec![Single; 5]);

        let late = photos(5)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| UiMessage {
                timestamp: if n == 4 {
                    msg.timestamp + GROUPING_WINDOW_SECS + 1
                } else {
                    msg.timestamp
                },
                ..msg
            })
            .collect::<Vec<_>>();
        assert_eq!(
            slots(&late, None),
            vec![Starts(4), Inside, Inside, Inside, Single]
        );

        let mine = photos(5)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| UiMessage {
                from_me: n == 0,
                ..msg
            })
            .collect::<Vec<_>>();
        assert_eq!(
            slots(&mine, None),
            vec![Single, Starts(4), Inside, Inside, Inside]
        );

        assert_eq!(
            slots(&photos(8), Some("p4")),
            vec![
                Starts(4),
                Inside,
                Inside,
                Inside,
                Starts(4),
                Inside,
                Inside,
                Inside
            ]
        );
    }
}
