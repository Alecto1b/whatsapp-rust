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
use iced::advanced::image::{self as core_image, Renderer as _};
use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, Renderer as _, layout, renderer};
use iced::border;
use iced::gradient::Linear;
use iced::widget::{button, column, container, image, row, space, stack, text};
use iced::{
    Alignment, Background, Color, ContentFit, Element, Gradient, Length, Padding, Pixels, Point,
    Rectangle, Renderer, Size, Theme, mouse,
};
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
pub(super) const SHADE: Color = Color::from_rgba(11.0 / 255.0, 20.0 / 255.0, 26.0 / 255.0, 0.5);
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
) -> Element<'a, Message> {
    let size = frame_size(attachment.kind, attachment.width.zip(attachment.height));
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

pub(super) fn shaded_meta<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    size: FrameSize,
) -> Element<'a, Message> {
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
        if size.width == size.height {
            return Element::new(SquareCover {
                handle,
                side: size.width,
            });
        }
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

/// The image widget does not honor Container's clipped viewport on every
/// renderer. A real renderer layer clips the painted Cover image at the tile.
struct SquareCover {
    handle: image::Handle,
    side: f32,
}

impl Widget<Message, Theme, Renderer> for SquareCover {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.side), Length::Fixed(self.side))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.resolve(
            Length::Fixed(self.side),
            Length::Fixed(self.side),
            Size::new(self.side, self.side),
        ))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let Some(size) = renderer.measure_image(&self.handle) else {
            return;
        };
        if size.width == 0 || size.height == 0 {
            return;
        }
        let drawn = ContentFit::Cover.fit(
            Size::new(size.width as f32, size.height as f32),
            bounds.size(),
        );
        let draw_rect = Rectangle::new(
            Point::new(
                bounds.center_x() - drawn.width / 2.0,
                bounds.center_y() - drawn.height / 2.0,
            ),
            drawn,
        );
        renderer.with_layer(clip, |renderer| {
            renderer.draw_image(
                core_image::Image {
                    border_radius: border::Radius::new(FRAME_RADIUS),
                    snap: true,
                    ..core_image::Image::new(self.handle.clone())
                },
                draw_rect,
                bounds,
            );
        });
    }
}

fn centered<'a>(content: Element<'a, Message>, size: FrameSize) -> Element<'a, Message> {
    container(content)
        .width(Length::Fixed(size.width))
        .height(Length::Fixed(size.height))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

pub(super) fn photo_frame<'a>(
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

pub(super) fn video_frame<'a>(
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
    fn media_without_dimensions_gets_the_default_frame() {
        assert_eq!(size(MediaKind::Image, None), (330.0, 330.0));
        assert_eq!(size(MediaKind::Video, Some((0, 720))), (330.0, 240.0));
    }
}
