use super::super::spinner;
use crate::model::{MediaKind, ReceiptStatus, UiMessage};
use crate::state::Message;
use crate::state::compose::ComposeAction;
use crate::state::media_send::can_retry_media;
use crate::theme::{Icon, icon, radius, spacing, typography};
use iced::border;
use iced::widget::{button, container, row, stack, text};
use iced::{Alignment, Background, Color, Element, Length, Padding};

const BADGE_SIZE: f32 = 48.0;
const RING_SIZE: f32 = 28.0;
const SCRIM: Color = Color::from_rgba(0.0, 0.0, 0.0, 0.5);

/// An own file still uploading shows a turning ring over its card, and one that
/// failed shows Retry there instead.
pub(super) fn over_card<'a>(
    msg: &'a UiMessage,
    kind: MediaKind,
    spinner_frame: u8,
    card: Element<'a, Message>,
) -> Element<'a, Message> {
    let badge = match msg.receipt {
        ReceiptStatus::Pending if msg.from_me => uploading(spinner_frame),
        ReceiptStatus::Failed if can_retry_media(msg) => retry(msg),
        _ => return card,
    };
    let (align_x, padding) = match kind {
        MediaKind::Document | MediaKind::Audio | MediaKind::VoiceNote => {
            (Alignment::End, Padding::from([0.0, spacing::MD]))
        }
        MediaKind::Image | MediaKind::Video | MediaKind::Sticker => {
            (Alignment::Center, Padding::ZERO)
        }
    };
    stack![
        card,
        container(badge)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(padding)
            .align_x(align_x)
            .align_y(Alignment::Center),
    ]
    .into()
}

fn uploading<'a>(spinner_frame: u8) -> Element<'a, Message> {
    container(spinner::ring(Color::WHITE, RING_SIZE, spinner_frame))
        .width(Length::Fixed(BADGE_SIZE))
        .height(Length::Fixed(BADGE_SIZE))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(|_theme| container::Style {
            background: Some(Background::Color(SCRIM)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        })
        .into()
}

pub(super) fn retry(msg: &UiMessage) -> Element<'_, Message> {
    button(
        row![
            icon(Icon::Refresh, 16.0, Color::WHITE),
            text("Retry")
                .size(typography::CHAT_PREVIEW)
                .color(Color::WHITE),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([8.0, 16.0]))
    .style(|_theme, status| button::Style {
        background: Some(Background::Color(match status {
            button::Status::Hovered | button::Status::Pressed => {
                Color::from_rgba(0.0, 0.0, 0.0, 0.65)
            }
            _ => SCRIM,
        })),
        border: border::rounded(radius::PILL),
        text_color: Color::WHITE,
        ..Default::default()
    })
    .on_press(Message::Compose(ComposeAction::RetryMediaSend(
        msg.id.clone(),
    )))
    .into()
}
