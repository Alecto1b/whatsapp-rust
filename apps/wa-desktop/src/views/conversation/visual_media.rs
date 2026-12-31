//! Photo and video bubbles, sized like WA Web's `WAWebMessageCropping`.

use super::{
    MetaInk, format_duration, format_file_size, media_download_pill, metadata_row_in, upload_state,
};
use crate::model::{MediaAttachment, MediaDownloadState, MediaKind, ThemeMode, UiMessage};
use crate::state::Message;
use crate::state::media_viewer::{ViewerAction, ViewerSource};
use crate::state::video::VideoAction;
use crate::theme::layout::{MEDIA_FRAME_WIDTH, MEDIA_PORTRAIT_WIDTH};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use iced::border;
use iced::gradient::Linear;
use iced::widget::{button, column, container, image, row, space, stack, text};
use iced::{Alignment, Background, Color, ContentFit, Element, Gradient, Length, Padding, Pixels};
use std::path::Path;

/// Below this a portrait photo is cropped instead of growing taller.
const MIN_ASPECT: f32 = 0.71;
/// Above this a panorama is cropped instead of growing flatter.
const MAX_ASPECT: f32 = 4.0;
const UNKNOWN_PHOTO_HEIGHT: f32 = 330.0;
const UNKNOWN_VIDEO_HEIGHT: f32 = 240.0;
pub(super) const MEDIA_BUBBLE_PADDING: f32 = 3.0;
pub(super) const MEDIA_TEXT_INSET: f32 = 6.0;
const FRAME_RADIUS: f32 = 6.0;
const CAPTION_PADDING: Padding = Padding {
    top: 7.0,
    right: 4.0,
    bottom: 5.0,
    left: 6.0,
};
const SHADE_HEIGHT: f32 = 28.0;
const SHADE: Color = Color::from_rgba(11.0 / 255.0, 20.0 / 255.0, 26.0 / 255.0, 0.5);
const META_OVER_MEDIA: Padding = Padding {
    top: 0.0,
    right: 8.0,
    bottom: 6.0,
    left: 0.0,
};
const PLAY_SIZE: f32 = 46.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FrameSize {
    pub width: f32,
    pub height: f32,
}

impl FrameSize {
    /// Fit the already aspect-clamped frame inside the actual bubble without
    /// growing it. Preserve exact square dimensions at fractional resize widths.
    fn fit_width(self, max_width: f32) -> Self {
        let width = self.width.min(max_width.max(0.0));
        if width == self.width {
            return self;
        }
        Self {
            width,
            height: if self.width == self.height {
                width
            } else {
                self.height * (width / self.width)
            },
        }
    }
}

pub(super) fn frame_size(kind: MediaKind, dimensions: Option<(u32, u32)>) -> FrameSize {
    let aspect = dimensions
        .filter(|&(width, height)| width > 0 && height > 0)
        .map(|(width, height)| width as f32 / height as f32);
    let Some(aspect) = aspect else {
        let height = if kind == MediaKind::Video {
            UNKNOWN_VIDEO_HEIGHT
        } else {
            UNKNOWN_PHOTO_HEIGHT
        };
        return FrameSize {
            width: MEDIA_FRAME_WIDTH,
            height,
        };
    };
    if aspect < 1.0 {
        return FrameSize {
            width: MEDIA_PORTRAIT_WIDTH,
            height: MEDIA_PORTRAIT_WIDTH / aspect.max(MIN_ASPECT),
        };
    }
    FrameSize {
        width: MEDIA_FRAME_WIDTH,
        height: MEDIA_FRAME_WIDTH / aspect.min(MAX_ASPECT),
    }
}

pub(super) fn is_visual(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Image | MediaKind::Video)
}

/// The whole bubble body: frame, then either the caption with the time after
/// it, or the time drawn over the bottom of the frame.
pub(super) fn bubble_body<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    caption: Option<&'a str>,
    spinner_frame: u8,
    content_width: f32,
) -> Element<'a, Message> {
    let size = frame_size(attachment.kind, attachment.width.zip(attachment.height))
        .fit_width(content_width);
    if size.width <= 0.0 || size.height <= 0.0 {
        return space().into();
    }
    let frame = match attachment.kind {
        MediaKind::Video => video_frame(mode, msg, attachment, size),
        _ => photo_frame(mode, msg, attachment, size),
    };
    let frame = upload_state::over_card(msg, attachment.kind, spinner_frame, frame);
    let Some(caption) = caption.filter(|caption| !caption.trim().is_empty()) else {
        return stack![frame, shaded_meta(mode, msg, size)].into();
    };
    let p = palette(mode);
    column![
        frame,
        container(
            row![
                text(caption)
                    .size(typography::MESSAGE_BODY)
                    .line_height(Pixels(typography::MESSAGE_LINE_HEIGHT))
                    .color(p.text_primary)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::WordOrGlyph),
                metadata_row_in(mode, msg, MetaInk::Bubble),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::End)
            .wrap()
            .vertical_spacing(spacing::XXS)
            .align_x(Alignment::End),
        )
        .width(Length::Fixed(size.width))
        .padding(CAPTION_PADDING),
    ]
    .into()
}

fn shaded_meta<'a>(mode: ThemeMode, msg: &'a UiMessage, size: FrameSize) -> Element<'a, Message> {
    let shade = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(SHADE_HEIGHT))
        .style(|_theme| container::Style {
            background: Some(Background::Gradient(Gradient::Linear(
                Linear::new(0.0)
                    .add_stop(0.0, SHADE)
                    .add_stop(1.0, Color { a: 0.0, ..SHADE }),
            ))),
            border: border::rounded(border::Radius::default().bottom(FRAME_RADIUS)),
            ..Default::default()
        });
    stack![
        container(shade)
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .align_y(Alignment::End),
        container(metadata_row_in(mode, msg, MetaInk::OverMedia))
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .padding(META_OVER_MEDIA)
            .align_x(Alignment::End)
            .align_y(Alignment::End),
    ]
    .into()
}

fn on_disk(path: Option<&Path>) -> Option<&Path> {
    path.filter(|path| path.is_file())
}

/// The picture behind a frame: the file itself, else the sender's blurred
/// thumbnail, else the bubble's inset colour.
fn backdrop<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    file: Option<&'a Path>,
    size: FrameSize,
) -> Element<'a, Message> {
    let fitted = |handle: image::Handle| -> Element<'a, Message> {
        image(handle)
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .content_fit(ContentFit::Cover)
            .border_radius(FRAME_RADIUS)
            .into()
    };
    if let Some(path) = file {
        return fitted(image::Handle::from_path(path));
    }
    if let Some(thumbnail) = &attachment.thumbnail {
        return fitted(thumbnail.blurred().clone());
    }
    container(space())
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .style(move |theme| container::Style {
            border: border::rounded(FRAME_RADIUS),
            ..styles::media_card(mode, msg.from_me)(theme)
        })
        .into()
}

fn centered<'a>(content: Element<'a, Message>, size: FrameSize) -> Element<'a, Message> {
    container(content)
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

fn photo_frame<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    size: FrameSize,
) -> Element<'a, Message> {
    let original = on_disk(attachment.local_path.as_deref());
    let file = on_disk(attachment.thumb_path.as_deref()).or(original);
    let picture = backdrop(mode, msg, attachment, file, size);
    if original.or(file).is_some() {
        return button(picture)
            .padding(0)
            .style(styles::menu_item_button(mode))
            .on_press(Message::MediaViewer(ViewerAction::Open {
                message_id: msg.id.clone(),
                source: ViewerSource::Chat,
            }))
            .into();
    }
    stack![
        picture,
        centered(
            media_download_pill(mode, msg, &attachment.download_state),
            size
        ),
    ]
    .into()
}

fn video_frame<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    size: FrameSize,
) -> Element<'a, Message> {
    let poster = on_disk(attachment.thumb_path.as_deref());
    let playable = poster.is_some() || attachment.download_state == MediaDownloadState::Ready;
    let center: Element<'a, Message> = if playable {
        container(icon(Icon::Play, 22.0, Color::WHITE))
            .width(Length::Fixed(PLAY_SIZE))
            .height(Length::Fixed(PLAY_SIZE))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.58))),
                border: border::rounded(radius::PILL),
                ..Default::default()
            })
            .into()
    } else {
        media_download_pill(mode, msg, &attachment.download_state)
    };
    let details = [
        Some(format_duration(attachment.duration_secs.unwrap_or(0))),
        (!playable)
            .then(|| attachment.file_size_bytes.map(format_file_size))
            .flatten(),
    ];
    let badge = container(
        row![icon(Icon::Video, 11.0, Color::WHITE)]
            .extend(
                details
                    .into_iter()
                    .flatten()
                    .map(|label| text(label).size(11.0).color(Color::WHITE).into()),
            )
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
    )
    .padding(Padding::from([2.0, 7.0]))
    .style(|_theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
        border: border::rounded(radius::PILL),
        ..Default::default()
    });
    let layers = stack![
        backdrop(mode, msg, attachment, poster, size),
        centered(center, size),
        container(badge)
            .width(Length::Fixed(size.width))
            .height(Length::Fixed(size.height))
            .padding(spacing::SM)
            .align_x(Alignment::Start)
            .align_y(Alignment::End),
    ];
    button(layers)
        .padding(0)
        .style(styles::menu_item_button(mode))
        .on_press(Message::Video(VideoAction::Open(msg.id.clone())))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(kind: MediaKind, dimensions: Option<(u32, u32)>) -> (f32, f32) {
        let frame = frame_size(kind, dimensions);
        (frame.width, frame.height)
    }

    #[test]
    fn photos_follow_their_shape_within_wa_web_limits() {
        assert_eq!(size(MediaKind::Image, Some((1600, 1200))), (330.0, 247.5));
        assert_eq!(size(MediaKind::Image, Some((900, 1200))), (240.0, 320.0));
        assert_eq!(size(MediaKind::Image, Some((500, 1000))).0, 240.0);
        assert!((size(MediaKind::Image, Some((500, 1000))).1 - 240.0 / 0.71).abs() < 0.01);
        assert_eq!(size(MediaKind::Image, Some((4000, 500))), (330.0, 82.5));
        assert_eq!(size(MediaKind::Image, Some((800, 800))), (330.0, 330.0));
    }

    #[test]
    fn small_bubble_width_scales_the_frame_without_recropping_or_growing() {
        for (kind, dimensions, cap) in [
            (MediaKind::Image, Some((1280, 720)), 241.0),
            (MediaKind::Image, Some((500, 1000)), 180.0),
            (MediaKind::Video, Some((4000, 500)), 241.0),
            (MediaKind::Video, None, 296.0),
        ] {
            let natural = frame_size(kind, dimensions);
            let fitted = natural.fit_width(cap);
            assert_eq!(fitted.width, cap);
            assert!((fitted.height - natural.height * cap / natural.width).abs() < 0.01);
            assert_eq!(natural.fit_width(600.0), natural);
        }
        for dimensions in [Some((800, 800)), None] {
            let natural = frame_size(MediaKind::Image, dimensions);
            let fitted = natural.fit_width(211.3);
            assert_eq!((fitted.width, fitted.height), (211.3, 211.3));
            for cap in [0.0, -1.0, f32::NAN] {
                let empty = natural.fit_width(cap);
                assert_eq!((empty.width, empty.height), (0.0, 0.0));
            }
        }
    }

    // Reuse the branch's fictional cycling photo, with a solid synthetic
    // thumbnail to make its actual paint extent unambiguous. No original or
    // media file is read, no transport or real account is involved.
    fn fictional_visual_state(
        size: (u32, u32),
        kind: MediaKind,
        drawer: crate::model::RightDrawerMode,
    ) -> crate::state::AppState {
        use crate::backend::inline_thumbnail::InlineThumbnail;
        use crate::model::{ChatId, MessageContent, RightDrawerMode};
        use crate::state::demo_seed::CHAT_CYCLING;
        use ::image::{ImageEncoder, Rgb, RgbImage};
        use std::sync::Arc;

        let mut state = crate::views::parity::sized_demo_state(
            "visual_frame_fit",
            ThemeMode::Dark,
            false,
            size,
        );
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CYCLING)));
        let mut photo = state
            .messages
            .iter()
            .find(|row| row.id.as_ref() == "cy-3")
            .unwrap()
            .clone();
        photo.id = Arc::from("visual-fit-fixture");
        photo.reactions.clear();
        photo.is_starred = false;
        let MessageContent::Media {
            attachment,
            caption,
        } = &mut photo.content
        else {
            panic!("fictional cycling photo")
        };
        attachment.kind = kind;
        attachment.mime_type = if kind == MediaKind::Video {
            "video/mp4".into()
        } else {
            "image/jpeg".into()
        };
        attachment.width = Some(1280);
        attachment.height = Some(720);
        attachment.duration_secs = (kind == MediaKind::Video).then_some(12);
        attachment.local_path = None;
        attachment.thumb_path = None;
        attachment.download_state = MediaDownloadState::RemoteAvailable;
        if kind == MediaKind::Video {
            *caption = None;
        }
        let pixels = RgbImage::from_pixel(64, 36, Rgb([238, 11, 224]));
        let mut jpeg = Vec::new();
        ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .write_image(pixels.as_raw(), 64, 36, ::image::ExtendedColorType::Rgb8)
            .unwrap();
        attachment.thumbnail = InlineThumbnail::from_jpeg(&jpeg);
        assert!(attachment.thumbnail.is_some());
        state.messages = vec![photo];
        if drawer != RightDrawerMode::Closed {
            let _ = state.update(Message::ToggleRightDrawer(drawer));
        }
        assert_eq!(state.right_drawer, drawer);
        state
    }

    #[test]
    fn constrained_photo_keeps_the_fictional_download_action_visible() {
        use crate::model::RightDrawerMode;
        for (size, drawer) in [
            ((1440, 900), RightDrawerMode::Closed),
            ((1440, 900), RightDrawerMode::SearchInChat),
            ((700, 800), RightDrawerMode::Closed),
        ] {
            let state = fictional_visual_state(size, MediaKind::Image, drawer);
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (size.0 as f32, size.1 as f32),
                crate::views::root(&state),
            );
            let label = ui.find("Download").unwrap().visible_bounds().unwrap();
            assert!(label.width > 0.0 && label.height > 0.0);
            ui.point_at(label.center());
            let _ = ui.simulate(iced_test::simulator::click());
            let actions: Vec<_> = ui.into_messages().collect();
            assert!(actions.iter().any(|action| matches!(action, Message::DownloadMedia(id) if id.as_ref() == "visual-fit-fixture")));
            // Inspect only. Do not dispatch the resulting download.
        }
    }

    #[test]
    #[ignore = "renders synthetic photo/video paint bounds with the actual Iced renderer"]
    fn actual_visual_paint_stays_inside_the_pushed_bubble() {
        use crate::backend::test_support::temp_dir;
        use crate::model::RightDrawerMode;
        use crate::theme::{UI_FONT, UI_FONT_FILES};
        for (size, kind, drawer, expected_width) in [
            (
                (1440, 900),
                MediaKind::Image,
                RightDrawerMode::Closed,
                330.0,
            ),
            (
                (1440, 900),
                MediaKind::Image,
                RightDrawerMode::SearchInChat,
                241.0,
            ),
            (
                (1440, 900),
                MediaKind::Video,
                RightDrawerMode::SearchInChat,
                241.0,
            ),
            ((700, 800), MediaKind::Video, RightDrawerMode::Closed, 330.0),
        ] {
            let state = fictional_visual_state(size, kind, drawer);
            let label = {
                let settings = iced::Settings {
                    default_font: UI_FONT,
                    fonts: UI_FONT_FILES.into_iter().map(Into::into).collect(),
                    ..Default::default()
                };
                let mut ui = iced_test::Simulator::with_size(
                    settings,
                    (size.0 as f32, size.1 as f32),
                    crate::views::root(&state),
                );
                ui.find("Download").unwrap().visible_bounds().unwrap()
            };
            let path = temp_dir("remote_visual_fit_paint").join("frame.png");
            crate::views::parity::render_png(&state, size, &path).expect("actual renderer");
            let frame = ::image::open(&path).expect("synthetic PNG").to_rgb8();
            // Above the central Download badge; magenta is uniquely the
            // fixture, not any background or label. Before the fix this
            // region can paint the full 330px image outside a 241px budget.
            let expected_height = expected_width * 720.0 / 1280.0;
            let y = (label.center_y() - expected_height * 0.30).round() as u32;
            assert!(y < size.1);
            let hits: Vec<_> = (0..size.0)
                .filter(|&x| {
                    let [r, g, b] = frame.get_pixel(x, y).0;
                    r > 200 && g < 60 && b > 170
                })
                .collect();
            let painted = hits.last().expect("marker must paint") - hits.first().unwrap() + 1;
            assert!(
                (painted as f32 - expected_width).abs() <= 4.0,
                "{drawer:?} {size:?}: painted {painted}, expected {expected_width}"
            );
            assert!(
                hits.len() as f32 >= expected_width - 4.0,
                "marker should be contiguous"
            );
        }
    }

    #[test]
    fn media_without_dimensions_gets_the_default_frame() {
        assert_eq!(size(MediaKind::Image, None), (330.0, 330.0));
        assert_eq!(size(MediaKind::Video, Some((0, 720))), (330.0, 240.0));
    }
}
