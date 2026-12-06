use super::{DATE_PILL_PADDING, medium_font};
use crate::model::ThemeMode;
use crate::state::floating_date::{TimelineAction, TimelineRow};
use crate::state::read_receipts::JumpBadge;
use crate::state::unread_divider::UnreadDivider;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use crate::views::{FONT_BOLD, geometry};
use iced::widget::{Column, button, column, container, sensor, stack, text};
use iced::{Alignment, Element, Length, Padding};

const UNREAD_STRIP_PADDING: f32 = 4.0;
const UNREAD_PILL_HEIGHT: f32 = 33.0;
const UNREAD_PILL_PADDING_X: f32 = 12.0;
const JUMP_BUTTON_SIZE: f32 = 44.0;
const JUMP_BADGE_HEIGHT: f32 = 20.0;
const JUMP_BADGE_OVERHANG: f32 = 6.0;
const JUMP_BUTTON_GAP: f32 = 8.0;
const MENTION_GLYPH_SIZE: f32 = 20.0;
const FLOATING_DATE_TOP: f32 = 8.5;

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

/// The timeline is always the first stack layer: iced drops widget state, scroll position
/// included, when the widget at a tree position changes type.
pub(super) fn with_overlays<'a>(
    mode: ThemeMode,
    timeline: Element<'a, Message>,
    floating_date: Option<String>,
    badge: Option<JumpBadge>,
) -> Element<'a, Message> {
    let buttons = badge.map(|badge| {
        let mention = badge
            .mentioned
            .then(|| round_button(mode, mention_glyph(mode)));
        let jump = round_button(
            mode,
            icon(
                Icon::ChevronDown,
                layout::HEADER_ICON,
                palette(mode).text_secondary,
            )
            .into(),
        );
        let jump = match badge.unseen {
            0 => jump,
            unseen => with_count(mode, jump, unseen),
        };
        container(
            column![mention, jump]
                .spacing(JUMP_BUTTON_GAP)
                .align_x(Alignment::End),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(Padding::ZERO.right(15.0).bottom(17.0))
    });

    stack![timeline]
        .push(floating_date.map(|label| floating_date_pill(mode, label)))
        .push(buttons)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Reports when `content` enters or leaves the timeline viewport, so the
/// floating date knows which rows are on screen.
pub(super) fn tracked<'a>(
    row: TimelineRow,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let shown = row.clone();
    sensor(content)
        .key(row.clone())
        .on_show(move |_| Message::Timeline(TimelineAction::Shown(shown.clone())))
        .on_hide(Message::Timeline(TimelineAction::Hidden(row)))
        .into()
}

fn floating_date_pill<'a>(mode: ThemeMode, label: String) -> Element<'a, Message> {
    let pill = container(
        text(label)
            .size(typography::DATE_SEPARATOR)
            .font(medium_font())
            .color(palette(mode).text_secondary),
    )
    .padding(DATE_PILL_PADDING)
    .style(styles::date_separator_pill(mode));
    container(pill)
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(Padding::ZERO.top(FLOATING_DATE_TOP))
        .into()
}

fn round_button<'a>(mode: ThemeMode, glyph: Element<'a, Message>) -> Element<'a, Message> {
    button(
        container(glyph)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(JUMP_BUTTON_SIZE))
    .height(Length::Fixed(JUMP_BUTTON_SIZE))
    .padding(0)
    .style(styles::floating_round_button(mode))
    .on_press(Message::JumpToBottom)
    .into()
}

fn mention_glyph<'a>(mode: ThemeMode) -> Element<'a, Message> {
    text("@")
        .size(MENTION_GLYPH_SIZE)
        .font(FONT_BOLD)
        .color(palette(mode).accent)
        .into()
}

fn with_count<'a>(
    mode: ThemeMode,
    jump: Element<'a, Message>,
    unseen: usize,
) -> Element<'a, Message> {
    let label = if unseen > 99 {
        "99+".to_owned()
    } else {
        unseen.to_string()
    };
    let count = container(
        text(label)
            .size(typography::UNREAD_BADGE)
            .font(FONT_BOLD)
            .color(palette(mode).on_accent),
    )
    .center_x(Length::Shrink)
    .center_y(Length::Fixed(JUMP_BADGE_HEIGHT))
    .padding(Padding::from([0.0, 6.0]))
    .style(styles::unread_badge(mode));
    let side = JUMP_BUTTON_SIZE + JUMP_BADGE_OVERHANG;
    stack![
        container(jump)
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .align_x(Alignment::End)
            .align_y(Alignment::End),
        count,
    ]
    .into()
}
