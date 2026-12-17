//! Full-screen media viewer. Sizes follow WhatsApp Web's media viewer styles: a 60 px
//! header, previous and next buttons 74 px clear of the media, a centred caption and
//! a 100 px strip of the other photos and videos at the bottom.

use super::avatar::{AvatarSubject, avatar};
use super::secondary::sender_photo;
use crate::model::{MediaAttachment, MediaDownloadState, MessageContent, ThemeMode, UiMessage};
use crate::state::media_hub::HubAction;
use crate::state::media_viewer::{MediaViewer, Shown, ViewerAction, ViewerItem};
use crate::state::selection::ForwardAction;
use crate::state::video::VideoAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use crate::timefmt;
use iced::advanced::image::{self as core_image, Renderer as _};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Layout, Shell, layout, renderer};
use iced::alignment::Horizontal;
use iced::widget::{
    button, column, container, image, mouse_area, opaque, row, scrollable, space, text,
};
use iced::{
    Alignment, Background, Border, ContentFit, Element, Event, Length, Padding, Point, Rectangle,
    Renderer, Size, Theme, mouse, window,
};
use std::sync::Arc;

const HEADER_HEIGHT: f32 = 60.0;
const STRIP_HEIGHT: f32 = 100.0;
const NAV_CLEARANCE: f32 = 74.0;
const NAV_SIZE: f32 = 40.0;
const SIDE_INSET: f32 = 20.0;
const THUMB_SIZE: f32 = 60.0;
const CAPTION_MAX_HEIGHT: f32 = 95.0;
const ZOOM_FACTOR: f32 = 2.0;
const PLAY_SIZE: f32 = 64.0;

pub fn view<'a>(state: &'a AppState, viewer: &'a MediaViewer) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let Some(item) = viewer.current() else {
        return space().into();
    };
    let live = item.message.as_ref().map(|shown| {
        state
            .messages
            .iter()
            .find(|m| m.id == shown.id && m.chat_id == shown.chat_id)
            .unwrap_or(shown)
    });

    let stage = row![
        nav_button(mode, Icon::Back, viewer.has_previous().then_some(-1)),
        container(stage_column(mode, item, live, viewer.zoomed))
            .width(Length::Fill)
            .height(Length::Fill),
        nav_button(mode, Icon::ChevronRight, viewer.has_next().then_some(1)),
    ]
    .spacing(NAV_CLEARANCE)
    .padding(Padding::from([0.0, SIDE_INSET]))
    .align_y(Alignment::Center)
    .height(Length::Fill);

    let body = column![header(state, item, live), stage, strip(viewer),]
        .width(Length::Fill)
        .height(Length::Fill);

    opaque(
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_theme| container::Style {
                background: Some(Background::Color(p.surface_default)),
                ..Default::default()
            }),
    )
}

fn stage_column<'a>(
    mode: ThemeMode,
    item: &'a ViewerItem,
    live: Option<&'a UiMessage>,
    zoomed: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let photo = match &item.shown {
        Shown::Photo(path) => Element::new(ZoomStage {
            handle: image::Handle::from_path(path),
            zoomed,
        }),
        Shown::PhotoPending => pending_photo_stage(mode, live),
        Shown::Video { poster } => video_stage(live, poster.as_deref()),
    };
    let caption = live.and_then(|message| match &message.content {
        MessageContent::Media {
            caption: Some(caption),
            ..
        } if !caption.trim().is_empty() && !zoomed => Some(caption.as_str()),
        _ => None,
    });
    let Some(caption) = caption else {
        return photo;
    };
    column![
        photo,
        container(
            scrollable(
                text(caption)
                    .size(typography::MESSAGE_BODY)
                    .line_height(iced::Pixels(19.0))
                    .color(p.text_secondary)
                    .align_x(Horizontal::Center)
                    .width(Length::Fill),
            )
            .height(Length::Shrink),
        )
        .max_height(CAPTION_MAX_HEIGHT)
        .width(Length::FillPortion(4))
        .padding(Padding::from([0.0, spacing::LG])),
    ]
    .spacing(spacing::MD)
    .align_x(Alignment::Center)
    .into()
}

fn attachment_of(message: &UiMessage) -> Option<&MediaAttachment> {
    match &message.content {
        MessageContent::Media { attachment, .. } => Some(attachment),
        _ => None,
    }
}

/// A video's frame on disk, else the blurred preview its sender embedded.
fn video_picture(
    poster: Option<&std::path::Path>,
    message: Option<&UiMessage>,
) -> Option<image::Handle> {
    poster.map(image::Handle::from_path).or_else(|| {
        message
            .and_then(attachment_of)
            .and_then(|attachment| attachment.thumbnail.as_ref())
            .map(|thumbnail| thumbnail.blurred().clone())
    })
}

fn photo_preview(message: Option<&UiMessage>) -> Option<image::Handle> {
    let path = message
        .and_then(attachment_of)
        .and_then(|attachment| attachment.thumb_path.as_deref())
        .filter(|path| path.is_file());
    video_picture(path, message)
}

fn thumbnail(item: &ViewerItem) -> Option<image::Handle> {
    match &item.shown {
        Shown::Photo(path) => Some(image::Handle::from_path(path)),
        Shown::PhotoPending => photo_preview(item.message.as_ref()),
        Shown::Video { poster } => video_picture(poster.as_deref(), item.message.as_ref()),
    }
}

fn pending_photo_stage<'a>(mode: ThemeMode, live: Option<&'a UiMessage>) -> Element<'a, Message> {
    let tint = palette(mode).text_primary;
    let Some(message) = live else {
        return space().width(Length::Fill).height(Length::Fill).into();
    };
    let downloading = attachment_of(message)
        .is_some_and(|attachment| attachment.download_state == MediaDownloadState::Downloading);
    let preview = photo_preview(live).map(|handle| {
        image(handle)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Contain)
    });
    let action: Element<'a, Message> = if downloading {
        text("Downloading photo…").color(tint).into()
    } else {
        button(text("Download photo"))
            .on_press(Message::DownloadMedia(Arc::clone(&message.id)))
            .into()
    };
    iced::widget::stack![
        container(preview).width(Length::Fill).height(Length::Fill),
        container(action).center(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// A video is shown by its frame with a play button that hands it to the video player.
fn video_stage<'a>(
    live: Option<&'a UiMessage>,
    poster: Option<&std::path::Path>,
) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match video_picture(poster, live) {
        Some(handle) => image(handle)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Contain)
            .into(),
        None => space().width(Length::Fill).height(Length::Fill).into(),
    };
    let play = live.map(|message| {
        button(
            container(icon(Icon::Play, 32.0, iced::Color::WHITE)).center(Length::Fixed(PLAY_SIZE)),
        )
        .padding(0)
        .style(move |_theme, _status| button::Style {
            background: Some(Background::Color(iced::Color::from_rgba(
                0.0, 0.0, 0.0, 0.5,
            ))),
            border: iced::border::rounded(PLAY_SIZE / 2.0),
            ..Default::default()
        })
        .on_press(Message::MediaViewer(ViewerAction::Then(Box::new(
            Message::Video(VideoAction::Open(Arc::clone(&message.id))),
        ))))
    });
    let layers = match play {
        Some(play) => vec![picture, container(play).center(Length::Fill).into()],
        None => vec![picture],
    };
    iced::widget::Stack::with_children(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn header<'a>(
    state: &'a AppState,
    item: &'a ViewerItem,
    live: Option<&'a UiMessage>,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let author: Element<'a, Message> = match live {
        Some(message) => {
            let now = timefmt::wall_clock(wacore::time::now_secs());
            let at = timefmt::wall_clock(message.timestamp);
            let when = format!(
                "{} at {}",
                timefmt::date_separator(at, now),
                timefmt::hour_minute(at)
            );
            let name = if message.from_me {
                "You"
            } else {
                message.sender_name.as_ref()
            };
            row![
                avatar(
                    mode,
                    AvatarSubject::Initial {
                        letter: name.chars().find(|c| c.is_alphabetic()).unwrap_or('?'),
                        color_idx: message.sender_color_idx,
                    },
                    sender_photo(state, message),
                    40.0,
                ),
                column![
                    text(name.to_string())
                        .size(typography::CHAT_TITLE)
                        .color(p.text_primary),
                    text(when)
                        .size(typography::CONV_SUBTITLE)
                        .color(p.text_secondary),
                ]
                .spacing(spacing::XXS),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center)
            .into()
        }
        None => text(
            match &item.shown {
                Shown::Photo(path) => path.file_name().and_then(|name| name.to_str()),
                Shown::Video { .. } | Shown::PhotoPending => None,
            }
            .unwrap_or("Photo")
            .to_string(),
        )
        .size(typography::CHAT_TITLE)
        .color(p.text_primary)
        .into(),
    };

    // From the Media hub the message may be in any chat, so the viewer only offers
    // to go to it: the other actions work on the open chat.
    let from_hub = state.library.media_hub.is_some();
    let go_to = live.filter(|_| from_hub).map(|message| {
        button(text("Go to message").size(typography::FILTER_CHIP))
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::MediaHub(HubAction::GoToMessage {
                chat_id: message.chat_id.clone(),
                message_id: Arc::clone(&message.id),
            }))
    });
    let actions = live.filter(|_| !from_hub).map(|message| {
        let then = |next: Message| Message::MediaViewer(ViewerAction::Then(Box::new(next)));
        row![
            action_button(
                mode,
                Icon::Reply,
                then(Message::StartReply(
                    super::conversation::build_quoted_message(message,)
                )),
            ),
            action_button(
                mode,
                Icon::Star,
                Message::ToggleStarMessage(Arc::clone(&message.id)),
            )
            .style(star_style(mode, message.is_starred)),
            action_button(
                mode,
                Icon::Forward,
                then(Message::Forward(ForwardAction::Open(vec![Arc::clone(
                    &message.id
                )]))),
            ),
        ]
        .spacing(spacing::SM)
    });

    let close = action_button(mode, Icon::Close, Message::MediaViewer(ViewerAction::Close));
    let download = action_button(
        mode,
        Icon::Download,
        Message::MediaViewer(ViewerAction::Save),
    )
    .on_press_maybe(
        item.saved_file()
            .map(|_| Message::MediaViewer(ViewerAction::Save)),
    );

    container(
        row![
            container(author).width(Length::Fill),
            row![]
                .push(go_to)
                .push(actions)
                .push(download)
                .push(close)
                .spacing(spacing::SM)
                .align_y(Alignment::Center),
        ]
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(HEADER_HEIGHT))
    .padding(Padding::from([0.0, SIDE_INSET]))
    .center_y(Length::Fixed(HEADER_HEIGHT))
    .into()
}

fn action_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    on_press: Message,
) -> button::Button<'a, Message> {
    button(
        container(icon(kind, 24.0, palette(mode).text_secondary)).center(Length::Fixed(NAV_SIZE)),
    )
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(on_press)
}

fn star_style(mode: ThemeMode, starred: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let base = styles::icon_button(mode)(theme, status);
        if !starred {
            return base;
        }
        button::Style {
            text_color: palette(mode).accent,
            ..base
        }
    }
}

fn nav_button<'a>(mode: ThemeMode, kind: Icon, step: Option<isize>) -> Element<'a, Message> {
    let Some(step) = step else {
        return space()
            .width(Length::Fixed(NAV_SIZE))
            .height(Length::Fixed(NAV_SIZE))
            .into();
    };
    let p = palette(mode);
    button(container(icon(kind, 24.0, p.text_primary)).center(Length::Fixed(NAV_SIZE)))
        .padding(0)
        .style(move |_theme, status| button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered | button::Status::Pressed => p.row_active,
                _ => p.row_hover,
            })),
            border: Border::default().rounded(radius::PILL),
            ..Default::default()
        })
        .on_press(Message::MediaViewer(ViewerAction::Step(step)))
        .into()
}

fn strip(viewer: &MediaViewer) -> Element<'_, Message> {
    if viewer.items.len() < 2 {
        return space().height(Length::Fixed(STRIP_HEIGHT)).into();
    }
    let thumbs = viewer.items.iter().enumerate().map(|(index, item)| {
        let selected = index == viewer.index;
        let thumb = thumbnail(item).map(|handle| {
            image(handle)
                .width(Length::Fixed(THUMB_SIZE))
                .height(Length::Fixed(THUMB_SIZE))
                .content_fit(ContentFit::Cover)
                .opacity(if selected { 1.0_f32 } else { 0.6 })
                .border_radius(radius::BUBBLE)
        });
        let picture: Element<'_, Message> = match (&item.shown, thumb) {
            (Shown::Photo(_) | Shown::PhotoPending, Some(thumb)) => thumb.into(),
            (Shown::Video { .. }, thumb) => iced::widget::stack![
                container(thumb)
                    .width(Length::Fixed(THUMB_SIZE))
                    .height(Length::Fixed(THUMB_SIZE))
                    .style(move |_theme| container::Style {
                        background: Some(Background::Color(iced::Color::BLACK)),
                        border: iced::border::rounded(radius::BUBBLE),
                        ..Default::default()
                    }),
                container(icon(Icon::Play, 20.0, iced::Color::WHITE))
                    .center(Length::Fixed(THUMB_SIZE)),
            ]
            .into(),
            (Shown::Photo(_) | Shown::PhotoPending, None) => {
                container(icon(Icon::Download, 20.0, iced::Color::WHITE))
                    .center(Length::Fixed(THUMB_SIZE))
                    .into()
            }
        };
        mouse_area(picture)
            .on_press(Message::MediaViewer(ViewerAction::Show(index)))
            .interaction(mouse::Interaction::Pointer)
            .into()
    });
    container(
        scrollable(row(thumbs).spacing(spacing::SM).align_y(Alignment::Center)).direction(
            scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(0).scroller_width(0),
            ),
        ),
    )
    .height(Length::Fixed(STRIP_HEIGHT))
    .center_x(Length::Fill)
    .center_y(Length::Fixed(STRIP_HEIGHT))
    .into()
}

/// The photo's on-screen rectangle. A shown photo fits the stage without growing past
/// its own size; zoomed, it doubles and follows the pointer across the parts that do
/// not fit.
fn placement(stage: Rectangle, photo: Size, zoomed: bool, pointer: Point) -> Rectangle {
    let fit = (stage.width / photo.width)
        .min(stage.height / photo.height)
        .min(1.0);
    let scale = if zoomed { fit * ZOOM_FACTOR } else { fit };
    let shown = Size::new(photo.width * scale, photo.height * scale);
    let axis = |origin: f32, extent: f32, length: f32, at: f32| {
        if length <= extent {
            origin + (extent - length) / 2.0
        } else {
            origin - ((at - origin) / extent).clamp(0.0, 1.0) * (length - extent)
        }
    };
    Rectangle {
        x: axis(stage.x, stage.width, shown.width, pointer.x),
        y: axis(stage.y, stage.height, shown.height, pointer.y),
        width: shown.width,
        height: shown.height,
    }
}

struct ZoomStage {
    handle: image::Handle,
    zoomed: bool,
}

#[derive(Default)]
struct StageState {
    pointer: Option<Point>,
}

impl ZoomStage {
    fn photo_rect(
        &self,
        renderer: &Renderer,
        stage: Rectangle,
        state: &StageState,
    ) -> Option<Rectangle> {
        let size = renderer.measure_image(&self.handle)?;
        let photo = Size::new(size.width as f32, size.height as f32);
        let pointer = state.pointer.unwrap_or_else(|| stage.center());
        Some(placement(stage, photo, self.zoomed, pointer))
    }
}

impl Widget<Message, Theme, Renderer> for ZoomStage {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<StageState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(StageState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let stage = layout.bounds();
        let state = tree.state.downcast_mut::<StageState>();
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if self.zoomed
                    && let Some(at) = cursor.position_over(stage)
                {
                    state.pointer = Some(at);
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(at) = cursor.position_over(stage)
                    && self
                        .photo_rect(renderer, stage, state)
                        .is_some_and(|photo| photo.contains(at))
                {
                    state.pointer = Some(at);
                    shell.publish(Message::MediaViewer(ViewerAction::ToggleZoom));
                    shell.capture_event();
                }
            }
            Event::Window(window::Event::RedrawRequested(_))
                if renderer.measure_image(&self.handle).is_none() =>
            {
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let stage = layout.bounds();
        let state = tree.state.downcast_ref::<StageState>();
        if let Some(photo) = self.photo_rect(renderer, stage, state) {
            renderer.draw_image(core_image::Image::new(self.handle.clone()), photo, stage);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let stage = layout.bounds();
        let state = tree.state.downcast_ref::<StageState>();
        let over_photo = cursor.position_over(stage).is_some_and(|at| {
            self.photo_rect(renderer, stage, state)
                .is_some_and(|photo| photo.contains(at))
        });
        match (over_photo, self.zoomed) {
            (false, _) => mouse::Interaction::default(),
            (true, false) => mouse::Interaction::ZoomIn,
            (true, true) => mouse::Interaction::ZoomOut,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: Rectangle = Rectangle {
        x: 100.0,
        y: 60.0,
        width: 800.0,
        height: 600.0,
    };

    #[test]
    fn a_photo_fits_the_stage_without_growing_past_its_size() {
        let big = placement(STAGE, Size::new(1600.0, 900.0), false, STAGE.center());
        assert_eq!(
            big,
            Rectangle::new(Point::new(100.0, 135.0), Size::new(800.0, 450.0))
        );
        let small = placement(STAGE, Size::new(200.0, 100.0), false, STAGE.center());
        assert_eq!(
            small,
            Rectangle::new(Point::new(400.0, 310.0), Size::new(200.0, 100.0))
        );
    }

    #[test]
    fn a_zoomed_photo_doubles_and_shows_the_side_under_the_pointer() {
        let photo = Size::new(1600.0, 900.0);
        let left = placement(STAGE, photo, true, Point::new(100.0, 60.0));
        assert_eq!(left.size(), Size::new(1600.0, 900.0));
        assert_eq!(left.position(), Point::new(100.0, 60.0));
        let right = placement(STAGE, photo, true, Point::new(900.0, 660.0));
        assert_eq!(right.x + right.width, 900.0);
        assert_eq!(right.y + right.height, 660.0);
    }

    #[test]
    fn a_zoomed_photo_that_still_fits_stays_centred() {
        let zoomed = placement(
            STAGE,
            Size::new(200.0, 100.0),
            true,
            Point::new(120.0, 80.0),
        );
        assert_eq!(
            zoomed,
            Rectangle::new(Point::new(300.0, 260.0), Size::new(400.0, 200.0))
        );
    }
}
