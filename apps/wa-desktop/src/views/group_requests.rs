//! WhatsApp Web's Pending requests row of group info and the drawer it opens.

use super::avatar::{AvatarSubject, avatar};
use super::spinner::ring;
use super::{FONT_MEDIUM, header_button};
use crate::model::{ChatDetails, ChatId, RightDrawerMode, ThemeMode};
use crate::state::group_requests::{RequestRow, RequestState};
use crate::state::groups::GroupAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use crate::timefmt;
use iced::widget::{button, column, container, rich_text, row, scrollable, space, span, text};
use iced::{Alignment, Element, Length, Padding};

const AVATAR: f32 = 44.0;
const ACTION: f32 = 36.0;

pub(super) fn entry_row<'a>(
    state: &AppState,
    details: &ChatDetails,
) -> Option<Element<'a, Message>> {
    let count = state.pending_request_count(details);
    let mode = state.theme_mode;
    let p = palette(mode);
    (count > 0).then(|| {
        button(
            row![
                container(icon(Icon::PersonSilhouette, 20.0, p.on_accent))
                    .center(Length::Fixed(36.0))
                    .style(move |_theme| container::Style {
                        background: Some(iced::Background::Color(p.accent)),
                        border: iced::border::rounded(18.0),
                        ..Default::default()
                    }),
                text("Pending requests")
                    .size(typography::MESSAGE_BODY)
                    .color(p.text_primary)
                    .width(Length::Fill),
                container(text(count.to_string()).size(typography::CHAT_TIME))
                    .padding(Padding::from([2.0, spacing::SM]))
                    .style(styles::unread_badge(mode)),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([6.0, spacing::XS]))
        .style(styles::drawer_row_button(mode))
        .on_press(Message::Groups(GroupAction::OpenRequests))
        .into()
    })
}

fn header<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    let back = header_button(Icon::Back, p.text_secondary)
        .style(styles::icon_button(mode))
        .on_press(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    container(
        row![
            back,
            text("Pending requests")
                .size(typography::CONV_HEADER_TITLE)
                .font(FONT_MEDIUM)
                .color(p.text_primary),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .style(styles::surface_header(mode))
    .into()
}

/// Admins are told why people wait here, with a way to the switch that causes it.
fn disclaimer<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    let spans: [text::Span<'a, Message>; 2] = [
        span("New members need admin approval to join this group. Change in "),
        span("group settings")
            .color(p.accent)
            .link(Message::Groups(GroupAction::OpenPermissions)),
    ];
    container(
        rich_text(spans)
            .on_link_click(|message| message)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .into()
}

fn empty_state<'a>(mode: ThemeMode, approval: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let explanation = if approval {
        "People who requested to join this group and are waiting to be approved will appear here."
    } else {
        "People who requested to join this group and are waiting to be approved will appear \
         here. Turn on admin approval in group settings."
    };
    container(
        column![
            text("No members to review")
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary),
            text(explanation)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary)
                .align_x(Alignment::Center),
        ]
        .spacing(spacing::SM)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::XXXL, spacing::XL]))
    .center_x(Length::Fill)
    .into()
}

/// The id of a row's Approve or Reject button.
pub(crate) fn answer_id(member: &ChatId, approve: bool) -> iced::widget::Id {
    let verb = if approve { "approve" } else { "reject" };
    iced::widget::Id::from(format!("{verb}-join-request:{}", member.as_str()))
}

fn answer_button<'a>(mode: ThemeMode, member: &ChatId, approve: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let (kind, tint) = if approve {
        (Icon::CheckSingle, p.accent)
    } else {
        (Icon::Close, p.text_secondary)
    };
    let press = Message::Groups(GroupAction::AnswerRequest(member.clone(), approve));
    container(
        button(container(icon(kind, 20.0, tint)).center(Length::Fill))
            .width(Length::Fixed(ACTION))
            .height(Length::Fixed(ACTION))
            .padding(0)
            .style(styles::icon_button(mode))
            .on_press(press),
    )
    .id(answer_id(member, approve))
    .into()
}

fn outcome<'a>(mode: ThemeMode, row_state: RequestState) -> Option<Element<'a, Message>> {
    let p = palette(mode);
    let tag = |label| {
        container(
            text(label)
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
        )
        .padding(Padding::from([2.0, spacing::SM]))
        .style(styles::admin_badge(mode))
        .into()
    };
    match row_state {
        RequestState::Approved => Some(tag("Approved")),
        RequestState::Rejected => Some(tag("Rejected")),
        RequestState::Failed => Some(icon(Icon::Info, 20.0, p.danger).into()),
        RequestState::Pending | RequestState::Answering => None,
    }
}

fn request_row<'a>(state: &'a AppState, entry: &'a RequestRow) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let request = &entry.request;
    let names = column![
        text(request.name.as_ref())
            .size(typography::MESSAGE_BODY)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None),
    ]
    .push(request.push_name.as_ref().map(|name| {
        text(format!("~{name}"))
            .size(typography::CHAT_TIME)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None)
    }))
    .width(Length::Fill)
    .clip(true);
    let actions: Element<'a, Message> = match entry.state {
        RequestState::Pending => row![
            answer_button(mode, &request.member, false),
            answer_button(mode, &request.member, true),
        ]
        .spacing(spacing::SM)
        .into(),
        RequestState::Answering => ring(p.accent, ACTION - spacing::SM, state.spinner_frame).into(),
        done => outcome(mode, done).unwrap_or_else(|| space().into()),
    };
    row![
        avatar(
            mode,
            AvatarSubject::Person,
            state.photo_of(request.member.as_str()),
            AVATAR,
        ),
        names,
        actions,
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .padding(Padding::from([spacing::SM, spacing::LG]))
    .into()
}

fn day_label(requested_at: i64, now: i64) -> String {
    let at = timefmt::wall_clock(requested_at);
    match (timefmt::wall_clock(now).date() - at.date()).num_days() {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => at.format("%B %-d, %Y").to_string(),
    }
}

/// The rows newest first, under the day each person asked.
fn request_list<'a>(state: &'a AppState, rows: &'a [RequestRow]) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now = wacore::time::now_secs();
    let day = |row: &RequestRow| row.request.requested_at.map(|at| day_label(at, now));
    let items = rows.iter().enumerate().flat_map(|(index, entry)| {
        let heading = day(entry)
            .filter(|label| index == 0 || day(&rows[index - 1]).as_ref() != Some(label))
            .map(|label| {
                container(
                    text(label)
                        .size(typography::CONV_SUBTITLE)
                        .color(p.text_secondary),
                )
                .padding(Padding::from([spacing::SM, spacing::LG]))
                .into()
            });
        heading.into_iter().chain([request_row(state, entry)])
    });
    column(items).width(Length::Fill).into()
}

pub fn drawer(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let reviewed = state
        .active_group_details()
        .map(|details| (details, state.group_controls(details)))
        .filter(|(_, controls)| controls.i_am_admin);
    let Some((details, controls)) = reviewed else {
        return column![header(mode)].width(Length::Fill).into();
    };
    let rows = state.join_requests(&details.chat_id);
    let list = if rows.is_empty() {
        empty_state(mode, controls.approval)
    } else {
        request_list(state, rows)
    };
    let body = column![]
        .push(controls.approval.then(|| disclaimer(mode)))
        .push(list)
        .width(Length::Fill);
    column![
        header(mode),
        scrollable(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .direction(styles::thin_scrollbar())
            .style(styles::scrollbar(mode)),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
