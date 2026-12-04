use super::{
    FONT_BOLD, FONT_MEDIUM, FONT_SEMIBOLD, avatar_badge, format_chat_timestamp,
    format_compact_count, horizontal_divider, message_preview_text, truncate_single_line,
};
use crate::model::{
    AuthState, ChannelSummary, CommunitySummary, NavTab, StarredMessageItem, StatusItem, ThemeMode,
    avatar_color_index_for,
};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding};

pub fn view(state: &AppState) -> Element<'_, Message> {
    match state.nav_tab {
        NavTab::Status => status_view(state),
        NavTab::Channels => channels_view(state),
        NavTab::Communities => communities_view(state),
        NavTab::Starred => starred_view(state),
        NavTab::Chats | NavTab::Archived | NavTab::Settings => status_view(state),
    }
}

fn panel_header<'a>(
    mode: ThemeMode,
    title: &'a str,
    back_to_chats: bool,
    trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let mut left_items: Vec<Element<'a, Message>> = Vec::new();
    if back_to_chats {
        left_items.push(
            button(icon(Icon::Back, 20.0, p.text_primary))
                .padding(spacing::SM)
                .style(styles::icon_button(mode))
                .on_press(Message::SelectNavTab(NavTab::Chats))
                .into(),
        );
    }
    left_items.push(
        text(title)
            .size(typography::PANEL_HEADER)
            .font(FONT_BOLD)
            .color(p.text_primary)
            .into(),
    );

    let mut header_row = row![
        row(left_items)
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        space::horizontal(),
    ]
    .width(Length::Fill)
    .align_y(Alignment::Center);

    if let Some(right) = trailing {
        header_row = header_row.push(right);
    }

    container(header_row)
        .width(Length::Fill)
        .height(Length::Fixed(layout::HEADER_HEIGHT))
        .padding(Padding::from([0.0, spacing::LG]))
        .center_y(Length::Fixed(layout::HEADER_HEIGHT))
        .style(styles::surface_header(mode))
        .into()
}

fn status_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_ts = wacore::time::now_secs();

    let (self_name, self_color) = match &state.auth {
        AuthState::Connected {
            self_jid,
            self_name,
            ..
        } => {
            let name = if self_name.trim().is_empty() {
                "ME"
            } else {
                self_name.as_str()
            };
            (name, avatar_color_index_for(self_jid))
        }
        _ => ("ME", 0),
    };

    let my_status = container(
        row![
            avatar_badge(mode, self_name, self_color, layout::AVATAR_ROW, 16.0),
            column![
                text("My status")
                    .size(typography::CHAT_TITLE)
                    .font(FONT_SEMIBOLD)
                    .color(p.text_primary),
                text("No recent updates")
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::XXS),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([spacing::MD, spacing::LG]));

    let recent: Vec<&StatusItem> = state.statuses.iter().filter(|s| !s.seen).collect();
    let viewed: Vec<&StatusItem> = state.statuses.iter().filter(|s| s.seen).collect();

    let mut items: Vec<Element<'_, Message>> = vec![my_status.into(), horizontal_divider(mode)];

    if state.statuses.is_empty() {
        items.push(empty_pane(
            mode,
            Icon::Status,
            "No status updates",
            "Status updates from your contacts will appear here.",
        ));
    } else {
        if !recent.is_empty() {
            items.push(section_heading(mode, "RECENT", true));
            for status in recent {
                items.push(status_row(mode, status, now_ts));
            }
        }
        if !viewed.is_empty() {
            items.push(section_heading(mode, "VIEWED", false));
            for status in viewed {
                items.push(status_row(mode, status, now_ts));
            }
        }
    }

    container(
        column![
            panel_header(mode, "Status", false, None),
            scrollable(column(items).spacing(spacing::XS).width(Length::Fill))
                .height(Length::Fill)
                .style(styles::scrollbar(mode)),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn status_row<'a>(mode: ThemeMode, status: &'a StatusItem, now_ts: i64) -> Element<'a, Message> {
    let p = palette(mode);

    let ringed_avatar = container(avatar_badge(
        mode,
        status.author_name.as_ref(),
        status.avatar_color_idx,
        44.0,
        15.0,
    ))
    .padding(2.5)
    .style(styles::avatar_ring(mode, !status.seen));

    let content = row![
        ringed_avatar,
        column![
            row![
                text(truncate_single_line(status.author_name.as_ref(), 24))
                    .size(typography::CHAT_TITLE)
                    .font(FONT_SEMIBOLD)
                    .color(p.text_primary)
                    .width(Length::Fill),
                text(format_chat_timestamp(status.timestamp, now_ts))
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
            text(truncate_single_line(&status.text_preview, 34))
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XS)
        .width(Length::Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    container(
        button(content)
            .width(Length::Fill)
            .padding(Padding::from([10.0, spacing::MD]))
            .style(styles::chat_row(mode, false))
            .on_press(Message::SelectStatus(status.id.clone())),
    )
    .padding(Padding::from([0.0, spacing::SM]))
    .into()
}

fn channels_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let now_ts = wacore::time::now_secs();

    let body: Element<'_, Message> = if state.channels.is_empty() {
        empty_pane(
            mode,
            Icon::Channels,
            "No followed channels",
            "Follow channels to stay updated on topics you care about.",
        )
    } else {
        let rows: Vec<Element<'_, Message>> = state
            .channels
            .iter()
            .map(|ch| {
                let selected = state.active_chat_id.as_ref() == Some(&ch.id);
                channel_row(mode, ch, selected, now_ts)
            })
            .collect();
        scrollable(
            column(rows)
                .spacing(spacing::XS)
                .padding(Padding::from([spacing::XS, spacing::SM]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .style(styles::scrollbar(mode))
        .into()
    };

    container(
        column![panel_header(mode, "Channels", false, None), body]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn channel_row<'a>(
    mode: ThemeMode,
    channel: &'a ChannelSummary,
    selected: bool,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let mut title_parts: Vec<Element<'a, Message>> = vec![
        text(truncate_single_line(channel.name.as_ref(), 22))
            .size(typography::CHAT_TITLE)
            .font(FONT_SEMIBOLD)
            .color(p.text_primary)
            .into(),
    ];
    if channel.verified {
        title_parts.push(icon(Icon::Verified, 15.0, p.verified).into());
    }

    let top_row = row![
        row(title_parts)
            .spacing(spacing::XS)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        text(format_chat_timestamp(channel.last_post_ts, now_ts))
            .size(typography::CHAT_TIME)
            .color(if channel.unread_count > 0 {
                p.accent
            } else {
                p.text_secondary
            }),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut bottom_row = row![
        text(truncate_single_line(&channel.last_post_preview, 30))
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .width(Length::Fill),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if channel.unread_count > 0 {
        bottom_row = bottom_row.push(
            container(
                text(channel.unread_count.to_string())
                    .size(typography::UNREAD_BADGE)
                    .font(FONT_BOLD)
                    .color(p.on_accent),
            )
            .padding(Padding::from([2.0, 6.0]))
            .style(styles::unread_badge(mode)),
        );
    }

    let follower_line = text(format!(
        "{} followers",
        format_compact_count(channel.subscribers)
    ))
    .size(typography::CHAT_TIME)
    .color(p.text_muted);

    button(
        row![
            avatar_badge(
                mode,
                channel.name.as_ref(),
                channel.avatar_color_idx,
                layout::AVATAR_ROW,
                16.0,
            ),
            column![top_row, bottom_row, follower_line]
                .spacing(spacing::XXS)
                .width(Length::Fill),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, spacing::MD]))
    .style(styles::chat_row(mode, selected))
    .on_press(Message::SelectChat(channel.id.clone()))
    .into()
}

fn communities_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let now_ts = wacore::time::now_secs();

    let body: Element<'_, Message> = if state.communities.is_empty() {
        empty_pane(
            mode,
            Icon::Communities,
            "No communities",
            "Communities organize related groups in one place.",
        )
    } else {
        let cards: Vec<Element<'_, Message>> = state
            .communities
            .iter()
            .map(|c| community_card(mode, c, state.active_chat_id.as_ref(), now_ts))
            .collect();
        scrollable(
            column(cards)
                .spacing(spacing::MD)
                .padding(Padding::from([spacing::SM, spacing::MD]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .style(styles::scrollbar(mode))
        .into()
    };

    container(
        column![panel_header(mode, "Communities", false, None), body]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn community_card<'a>(
    mode: ThemeMode,
    community: &'a CommunitySummary,
    active_chat_id: Option<&crate::model::ChatId>,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let header = row![
        avatar_badge(
            mode,
            community.name.as_ref(),
            community.avatar_color_idx,
            44.0,
            15.0,
        ),
        column![
            text(truncate_single_line(community.name.as_ref(), 26))
                .size(typography::CHAT_TITLE)
                .font(FONT_SEMIBOLD)
                .color(p.text_primary),
            text(format!("{} linked groups", community.subgroup_count))
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let mut items: Vec<Element<'a, Message>> = vec![header.into()];

    if !community.description.trim().is_empty() {
        items.push(
            text(truncate_single_line(&community.description, 88))
                .size(typography::FILTER_CHIP)
                .color(p.text_secondary)
                .into(),
        );
    }

    if !community.subgroups.is_empty() {
        items.push(horizontal_divider(mode));
        for subgroup in &community.subgroups {
            let selected = active_chat_id == Some(&subgroup.id);
            let mut sub_row = row![
                avatar_badge(
                    mode,
                    subgroup.title.as_ref(),
                    subgroup.id.avatar_color_index(),
                    34.0,
                    12.0,
                ),
                column![
                    row![
                        text(truncate_single_line(subgroup.title.as_ref(), 22))
                            .size(typography::SECTION_TITLE)
                            .font(FONT_MEDIUM)
                            .color(p.text_primary)
                            .width(Length::Fill),
                        text(format_chat_timestamp(subgroup.last_message_ts, now_ts))
                            .size(typography::CHAT_TIME)
                            .color(p.text_secondary),
                    ]
                    .spacing(spacing::SM)
                    .align_y(Alignment::Center),
                    text(truncate_single_line(&subgroup.last_message_preview, 28))
                        .size(typography::FILTER_CHIP)
                        .color(p.text_secondary),
                ]
                .spacing(spacing::XXS)
                .width(Length::Fill),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            if subgroup.unread_count > 0 {
                sub_row = sub_row.push(
                    container(
                        text(subgroup.unread_count.to_string())
                            .size(typography::UNREAD_BADGE)
                            .font(FONT_BOLD)
                            .color(p.on_accent),
                    )
                    .padding(Padding::from([2.0, 6.0]))
                    .style(styles::unread_badge(mode)),
                );
            }

            items.push(
                button(sub_row)
                    .width(Length::Fill)
                    .padding(Padding::from([8.0, spacing::SM]))
                    .style(styles::chat_row(mode, selected))
                    .on_press(Message::SelectChat(subgroup.id.clone()))
                    .into(),
            );
        }
    }

    container(column(items).spacing(spacing::SM).width(Length::Fill))
        .width(Length::Fill)
        .padding(spacing::MD)
        .style(styles::surface_elevated(mode))
        .into()
}

fn starred_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_ts = wacore::time::now_secs();

    let count_badge = if state.starred_messages.is_empty() {
        None
    } else {
        Some(
            container(
                text(state.starred_messages.len().to_string())
                    .size(typography::CHAT_TIME)
                    .font(FONT_SEMIBOLD)
                    .color(p.text_secondary),
            )
            .padding(Padding::from([2.0, 8.0]))
            .style(styles::search_pill_box(mode))
            .into(),
        )
    };

    let body: Element<'_, Message> = if state.starred_messages.is_empty() {
        empty_pane(
            mode,
            Icon::Starred,
            "No starred messages",
            "Star important messages in any chat to find them quickly here.",
        )
    } else {
        let rows: Vec<Element<'_, Message>> = state
            .starred_messages
            .iter()
            .map(|item| starred_message_row(mode, item, now_ts))
            .collect();
        scrollable(
            column(rows)
                .spacing(spacing::SM)
                .padding(Padding::from([spacing::SM, spacing::MD]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .style(styles::scrollbar(mode))
        .into()
    };

    container(
        column![panel_header(mode, "Starred", true, count_badge), body,]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn starred_message_row<'a>(
    mode: ThemeMode,
    item: &'a StarredMessageItem,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);
    let snippet = truncate_single_line(&message_preview_text(&item.message.content), 90);
    let sender = if item.message.from_me {
        "You"
    } else {
        item.message.sender_name.as_ref()
    };

    let meta_row = row![
        avatar_badge(mode, sender, item.message.sender_color_idx, 24.0, 10.0,),
        text(truncate_single_line(sender, 16))
            .size(typography::FILTER_CHIP)
            .font(FONT_SEMIBOLD)
            .color(p.text_primary),
        icon(Icon::ChevronRight, 12.0, p.text_muted),
        text(truncate_single_line(item.chat_title.as_ref(), 16))
            .size(typography::FILTER_CHIP)
            .color(p.text_secondary)
            .width(Length::Fill),
        text(format_chat_timestamp(item.message.timestamp, now_ts))
            .size(typography::CHAT_TIME)
            .color(p.text_muted),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let snippet_box = container(
        row![
            text(snippet)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_primary)
                .width(Length::Fill),
            icon(Icon::Star, 13.0, p.warning),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .style(styles::quoted_reply_box(mode, item.message.from_me));

    button(
        column![meta_row, snippet_box]
            .spacing(spacing::SM)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::chat_row(mode, false))
    .on_press(Message::SelectChat(item.chat_id.clone()))
    .into()
}

fn section_heading<'a>(mode: ThemeMode, label: &'a str, accent: bool) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        text(label)
            .size(typography::CHAT_TIME)
            .font(FONT_SEMIBOLD)
            .color(if accent { p.accent } else { p.text_secondary }),
    )
    .padding(Padding {
        top: spacing::MD,
        right: spacing::LG,
        bottom: spacing::XS,
        left: spacing::LG,
    })
    .into()
}

fn empty_pane<'a>(
    mode: ThemeMode,
    kind: Icon,
    title: &'a str,
    subtitle: &'a str,
) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        column![
            icon(kind, 34.0, p.text_muted),
            text(title)
                .size(typography::SECTION_TITLE)
                .font(FONT_SEMIBOLD)
                .color(p.text_primary),
            text(subtitle)
                .size(typography::FILTER_CHIP)
                .color(p.text_secondary),
        ]
        .spacing(spacing::SM)
        .align_x(Alignment::Center)
        .max_width(260.0),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(spacing::XXL)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .into()
}
