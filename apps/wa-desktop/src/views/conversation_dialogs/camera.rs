use super::super::overlays::{dialog_header, modal, round_action};
use super::{DIALOG_WIDTH, field};
use crate::model::ThemeMode;
use crate::state::Message;
use crate::state::recording::{CaptureAction, PHOTO_CAPTION_ID};
use crate::theme::{Icon, icon, palette, spacing, typography};
use iced::widget::{column, container, image, row, text};
use iced::{Alignment, ContentFit, Element, Length};
use std::path::Path;

const PREVIEW_HEIGHT: f32 = 300.0;

pub fn capturing<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    modal(
        mode,
        DIALOG_WIDTH,
        column![
            header(mode),
            container(
                column![
                    icon(Icon::Camera, 48.0, p.text_secondary),
                    text("Taking photo...")
                        .size(typography::CHAT_PREVIEW)
                        .color(p.text_secondary),
                ]
                .spacing(spacing::MD)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fixed(PREVIEW_HEIGHT))
            .center_x(Length::Fill)
            .center_y(Length::Fixed(PREVIEW_HEIGHT)),
        ]
        .spacing(spacing::MD),
    )
}

pub fn preview<'a>(mode: ThemeMode, path: &'a Path, caption: &'a str) -> Element<'a, Message> {
    let send = Message::Capture(CaptureAction::SendPhoto);
    modal(
        mode,
        DIALOG_WIDTH,
        column![
            header(mode),
            image(image::Handle::from_path(path))
                .width(Length::Fill)
                .height(Length::Fixed(PREVIEW_HEIGHT))
                .content_fit(ContentFit::Contain),
            row![
                field(
                    mode,
                    Some(PHOTO_CAPTION_ID),
                    "Add a caption",
                    caption,
                    |value| Message::Capture(CaptureAction::PhotoCaptionChanged(value)),
                    send.clone(),
                ),
                round_action(mode, Icon::Send, Some(send)),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        ]
        .spacing(spacing::MD),
    )
}

fn header<'a>(mode: ThemeMode) -> Element<'a, Message> {
    dialog_header(
        mode,
        "Take photo",
        Message::Capture(CaptureAction::DiscardPhoto),
    )
}
