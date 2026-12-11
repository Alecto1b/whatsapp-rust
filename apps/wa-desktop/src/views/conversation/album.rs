//! Runs of photos and videos drawn as one 2x2 grid, as in WA Web's
//! `WAWebMessageListAlbums` and `WAWebMediaAlbumGrid`.

use super::upload_state;
use super::visual_media::{FrameSize, SHADE, photo_frame, shaded_meta, video_frame};
use crate::model::{MediaKind, MessageContent, ThemeMode, UiMessage};
use crate::state::Message;
use crate::state::media_viewer::ViewerAction;
use crate::theme::layout::MEDIA_FRAME_WIDTH;
use crate::timefmt;
use iced::widget::{column, container, mouse_area, row, space, stack, text};
use iced::{Background, Color, Element, Length, mouse};
use std::sync::Arc;

/// WA Web only draws a run as an album from this many items.
pub(super) const ALBUM_MIN_SIZE: usize = 4;
const ALBUM_MAX_SIZE: usize = 102;
/// Items further apart than this start a new album.
const GROUPING_WINDOW_SECS: i64 = 600;
const GRID_COLUMNS: usize = 2;
const TILES: usize = 4;
const GAP: f32 = 3.0;
const OVERFLOW_TEXT_SIZE: f32 = 26.0;
const TILE_RADIUS: f32 = 6.0;
pub(super) const OVERFLOW_ID: &str = "album-overflow";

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
    !attachment.view_once
        && matches!(attachment.kind, MediaKind::Image | MediaKind::Video)
        && caption
            .as_deref()
            .is_none_or(|caption| caption.trim().is_empty())
        && msg.quoted.is_none()
}

/// Children of a known album stay with that album; only media without a
/// parent falls back to sender and time, as in WA Web's `canBeGroupedAsAlbum`.
fn joins(previous: &UiMessage, next: &UiMessage, breaks_before: Option<&str>) -> bool {
    is_album_item(next)
        && breaks_before != Some(next.id.as_ref())
        && album_parent(next) == album_parent(previous)
        && next.sender_jid == previous.sender_jid
        && next.from_me == previous.from_me
        && next.is_forwarded == previous.is_forwarded
        && next.timestamp - previous.timestamp <= GROUPING_WINDOW_SECS
        && timefmt::wall_clock(next.timestamp).date()
            == timefmt::wall_clock(previous.timestamp).date()
}

fn album_parent(msg: &UiMessage) -> Option<&str> {
    match &msg.content {
        MessageContent::Media { attachment, .. } => attachment.album_parent.as_deref(),
        _ => None,
    }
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
        // Cover-fitted images can exceed their layout rectangle on draw.
        // Clip each tile before stacking the overflow scrim over it.
        let tile: Element<'_, Message> = container(tile(mode, msg, size, spinner_frame))
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .clip(true)
            .into();
        if index == TILES - 1 && items.len() > TILES {
            stack![tile, overflow(hidden, items)].into()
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

/// Lies over the fourth tile and takes exactly its bounds, so the scrim cannot drift from the
/// picture under it. As WA Web's `zoomMsg`, it opens the viewer at the album's first item, from
/// where every photo and video of the album can be stepped through.
fn overflow<'a>(hidden: usize, items: &[UiMessage]) -> Element<'a, Message> {
    let scrim = container(
        text(format!("+{hidden}"))
            .size(OVERFLOW_TEXT_SIZE)
            .color(Color::WHITE),
    )
    .id(OVERFLOW_ID)
    .center(Length::Fill)
    .clip(true)
    .style(|_theme| container::Style {
        background: Some(Background::Color(SHADE)),
        border: iced::border::rounded(TILE_RADIUS),
        ..Default::default()
    });
    mouse_area(scrim)
        .on_press(Message::MediaViewer(ViewerAction::OpenAlbum {
            message_ids: items.iter().map(|item| Arc::clone(&item.id)).collect(),
        }))
        .interaction(mouse::Interaction::Pointer)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::client_bridge::local_attachment;
    use crate::model::{ChatId, MediaAttachment, ReceiptStatus, SendAs};
    use std::path::Path;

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

    fn in_album(msg: UiMessage, parent: &str) -> UiMessage {
        let MessageContent::Media { attachment, .. } = msg.content else {
            return msg;
        };
        UiMessage {
            content: MessageContent::Media {
                attachment: Box::new(MediaAttachment {
                    album_parent: Some(Arc::from(parent)),
                    ..*attachment
                }),
                caption: None,
            },
            ..msg
        }
    }

    #[test]
    fn photos_of_different_albums_never_share_a_grid() {
        use AlbumSlot::{Inside, Single, Starts};
        let two_albums: Vec<UiMessage> = photos(8)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| in_album(msg, if n < 4 { "album-a" } else { "album-b" }))
            .collect();
        assert_eq!(
            slots(&two_albums, None),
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

        let split: Vec<UiMessage> = photos(6)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| in_album(msg, if n < 3 { "album-a" } else { "album-b" }))
            .collect();
        assert_eq!(slots(&split, None), vec![Single; 6]);

        let album_then_loose: Vec<UiMessage> = photos(8)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| if n < 4 { in_album(msg, "album-a") } else { msg })
            .collect();
        assert_eq!(
            slots(&album_then_loose, None),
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

        let loose_then_album: Vec<UiMessage> = photos(6)
            .into_iter()
            .enumerate()
            .map(|(n, msg)| if n < 2 { msg } else { in_album(msg, "album-a") })
            .collect();
        assert_eq!(
            slots(&loose_then_album, None),
            vec![Single, Single, Starts(4), Inside, Inside, Inside]
        );
    }

    /// An album whose files exist, so every tile can be opened.
    fn album_on_disk(label: &str, names: &[&str]) -> Vec<UiMessage> {
        let dir = crate::backend::test_support::temp_dir(label);
        names
            .iter()
            .enumerate()
            .map(|(n, name)| {
                let path = dir.join(name);
                std::fs::write(&path, b"media").expect("media file");
                UiMessage {
                    content: MessageContent::Media {
                        attachment: Box::new(local_attachment(&path, SendAs::Detect, None)),
                        caption: None,
                    },
                    ..photo(&format!("m{n}"), START + n as i64)
                }
            })
            .collect()
    }

    fn grid(items: &[UiMessage]) -> iced_test::Simulator<'_, Message> {
        iced_test::simulator(body(ThemeMode::Dark, items, 0))
    }

    #[test]
    fn the_count_covers_exactly_the_fourth_tile_and_opens_the_viewer_at_the_first_item() {
        let photos = album_on_disk(
            "album_overflow_photos",
            &["1.jpg", "2.jpg", "3.jpg", "4.jpg", "5.jpg", "6.jpg"],
        );
        let mixed = album_on_disk(
            "album_overflow_mixed",
            &["1.jpg", "2.mp4", "3.jpg", "4.mp4", "5.jpg"],
        );
        let side = tile_size().width;
        let fourth = iced::Rectangle {
            x: side + GAP,
            y: side + GAP,
            width: side,
            height: side,
        };
        for (items, count) in [(&photos, "+3"), (&mixed, "+2")] {
            let opens = Message::MediaViewer(ViewerAction::OpenAlbum {
                message_ids: items.iter().map(|item| Arc::clone(&item.id)).collect(),
            });
            let mut ui = grid(items);
            let scrim = ui
                .find(iced::widget::Id::new(OVERFLOW_ID))
                .expect("the count over the fourth tile")
                .bounds();
            assert_eq!(scrim, fourth, "{count}");

            let _ = ui.click(count).expect("the count");
            let messages: Vec<Message> = ui.into_messages().collect();
            assert_eq!(
                messages
                    .iter()
                    .map(|m| format!("{m:?}"))
                    .collect::<Vec<_>>(),
                vec![format!("{opens:?}")]
            );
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
