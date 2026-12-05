use super::super::overlays::check_indicator;
use crate::model::{MessageContent, PollOptionView, ThemeMode, UiMessage};
use crate::state::Message;
use crate::state::compose::ComposeAction;
use crate::theme::{Icon, icon, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Background, Element, Length, Padding};
use std::sync::Arc;

const POLL_WIDTH: f32 = 272.0;
const TRACK_WIDTH: f32 = 244.0;
const TRACK_HEIGHT: f32 = 6.0;

pub fn view<'a>(mode: ThemeMode, msg: &'a UiMessage) -> Option<Element<'a, Message>> {
    let MessageContent::Poll {
        question,
        options,
        total_votes,
    } = &msg.content
    else {
        return None;
    };
    let p = palette(mode);
    let header = row![
        icon(Icon::Poll, 16.0, p.accent),
        text(question)
            .size(typography::MESSAGE_BODY)
            .font(super::medium_font())
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let choices = column(options.iter().enumerate().map(|(index, option)| {
        let vote = Message::Compose(ComposeAction::VotePoll {
            message_id: Arc::clone(&msg.id),
            option_index: index,
        });
        choice(mode, option, *total_votes, vote)
    }))
    .spacing(spacing::XS);

    let vote_label = if *total_votes == 1 {
        "1 vote".to_string()
    } else {
        format!("{total_votes} votes")
    };

    Some(
        column![
            header,
            choices,
            text(vote_label)
                .size(typography::BUBBLE_TIME)
                .color(p.text_muted),
        ]
        .spacing(spacing::SM)
        .width(Length::Fixed(POLL_WIDTH))
        .into(),
    )
}

fn bar<'a>(width: f32, color: iced::Color) -> Element<'a, Message> {
    container(
        space()
            .width(Length::Fixed(width))
            .height(Length::Fixed(TRACK_HEIGHT)),
    )
    .style(move |_theme| container::Style {
        background: Some(Background::Color(color)),
        border: border::rounded(radius::PILL),
        ..Default::default()
    })
    .into()
}

fn choice<'a>(
    mode: ThemeMode,
    option: &'a PollOptionView,
    total_votes: u32,
    vote: Message,
) -> Element<'a, Message> {
    let p = palette(mode);
    let ratio = (option.votes as f32 / total_votes.max(1) as f32).clamp(0.0, 1.0);
    let fill = (ratio * TRACK_WIDTH).max(if option.votes > 0 { 6.0 } else { 0.0 });
    let (bar_color, count_color) = if option.selected_by_me {
        (p.accent, p.accent)
    } else {
        (p.accent_alt, p.text_secondary)
    };

    let label = row![
        text(option.name.as_str())
            .size(typography::CHAT_PREVIEW)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .width(Length::Fill),
        text(option.votes.to_string())
            .size(typography::DATE_PILL)
            .font(super::medium_font())
            .color(count_color),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let track = container(bar(fill, bar_color))
        .width(Length::Fill)
        .height(Length::Fixed(TRACK_HEIGHT))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.border_divider)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });

    button(
        row![
            check_indicator(mode, option.selected_by_me, true),
            column![label, track].spacing(spacing::XS),
        ]
        .spacing(spacing::SM),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::XS, 0.0]))
    .style(styles::menu_item_button(mode))
    .on_press(vote)
    .into()
}
