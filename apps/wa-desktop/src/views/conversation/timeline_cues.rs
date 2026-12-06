use super::medium_font;
use crate::model::ThemeMode;
use crate::state::unread_divider::UnreadDivider;
use crate::state::{AppState, Message};
use crate::theme::{spacing, styles, typography};
use crate::views::geometry;
use iced::widget::{Column, column, container, text};
use iced::{Element, Length, Padding};

const UNREAD_STRIP_PADDING: f32 = 4.0;
const UNREAD_PILL_HEIGHT: f32 = 33.0;
const UNREAD_PILL_PADDING_X: f32 = 12.0;

/// The unread strip spans the whole timeline width, outside the centered
/// message column, so the feed is framed in two halves around it.
pub(super) fn feed_around_divider<'a>(
    state: &'a AppState,
    above: Option<Column<'a, Message>>,
    below: Column<'a, Message>,
) -> Element<'a, Message> {
    let padding = geometry::timeline_padding(state.window_width);
    let framed = |feed: Column<'a, Message>, padding: Padding| {
        container(
            container(feed)
                .width(Length::Fill)
                .max_width(geometry::TIMELINE_MAX_WIDTH)
                .padding(padding),
        )
        .center_x(Length::Fill)
    };
    match (above, &state.unread_divider) {
        (Some(above), Some(divider)) => column![
            framed(above, padding.bottom(spacing::SM)),
            unread_strip(state.theme_mode, divider),
            framed(below, padding.top(spacing::MD - spacing::SM)),
        ]
        .width(Length::Fill)
        .into(),
        _ => framed(below, padding).into(),
    }
}

fn unread_strip<'a>(mode: ThemeMode, divider: &UnreadDivider) -> Element<'a, Message> {
    let pill = container(
        text(divider.label())
            .size(typography::DATE_SEPARATOR)
            .font(medium_font()),
    )
    .height(Length::Fixed(UNREAD_PILL_HEIGHT))
    .center_y(Length::Fixed(UNREAD_PILL_HEIGHT))
    .padding(Padding::from([0.0, UNREAD_PILL_PADDING_X]))
    .style(styles::unread_divider_pill(mode));
    container(pill)
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(Padding::from([UNREAD_STRIP_PADDING, 0.0]))
        .style(styles::unread_divider_strip(mode))
        .into()
}
