use super::{
    FONT_BOLD, FONT_MEDIUM, FONT_SEMIBOLD, avatar_badge, format_chat_timestamp,
    truncate_single_line,
};
use crate::model::{
    ChatFilter, ChatSummary, MediaBadge, NavTab, PresenceState, ReceiptStatus, ThemeMode,
};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{button, column, container, row, scrollable, space, stack, text, text_input};
use iced::{Alignment, Element, Length, Padding};

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let is_archived_view = state.nav_tab == NavTab::Archived;
    let now_ts = wacore::time::now_secs();

    let header = header_bar(mode, is_archived_view);
    let search_bar = search_pill(mode, &state.search_query);

    let mut top_items: Vec<Element<'_, Message>> = vec![header, search_bar];

    if !is_archived_view {
        top_items.push(filter_chips_row(mode, state.chat_filter));
    }

    if !is_archived_view && state.archived_count > 0 && state.search_query.trim().is_empty() {
        top_items.push(archived_banner_row(mode, state.archived_count));
    }

    let visible_chats = filter_chats(
        &state.chats,
        is_archived_view,
        state.chat_filter,
        &state.search_query,
    );

    let list_body: Element<'_, Message> = if visible_chats.is_empty() {
        let empty_text = if !state.search_query.trim().is_empty() {
            "No chats match your search"
        } else if is_archived_view {
            "No archived chats"
        } else {
            match state.chat_filter {
                ChatFilter::All => "No conversations yet",
                ChatFilter::Unread => "No unread chats",
                ChatFilter::Favorites => "No favorite chats",
                ChatFilter::Groups => "No group chats",
            }
        };
        container(
            column![
                icon(Icon::Chats, 32.0, p.text_muted),
                text(empty_text)
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::SM)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    } else {
        let rows: Vec<Element<'_, Message>> = visible_chats
            .into_iter()
            .map(|chat| {
                let selected = state.active_chat_id.as_ref() == Some(&chat.id);
                chat_row_item(mode, chat, selected, now_ts)
            })
            .collect();

        scrollable(
            column(rows)
                .spacing(spacing::XXS)
                .padding(Padding::from([spacing::XS, spacing::SM]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .style(styles::scrollbar(mode))
        .into()
    };

    top_items.push(list_body);

    container(column(top_items).width(Length::Fill).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(styles::surface_panel(mode))
        .into()
}

fn header_bar<'a>(mode: ThemeMode, is_archived: bool) -> Element<'a, Message> {
    let p = palette(mode);

    let left: Element<'a, Message> = if is_archived {
        row![
            button(icon(Icon::Back, 20.0, p.text_primary))
                .padding(spacing::SM)
                .style(styles::icon_button(mode))
                .on_press(Message::SelectNavTab(NavTab::Chats)),
            text("Archived")
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .into()
    } else {
        text("Chats")
            .size(typography::PANEL_HEADER)
            .font(FONT_BOLD)
            .color(p.text_primary)
            .into()
    };

    let right = row![
        button(icon(Icon::Plus, 20.0, p.text_secondary))
            .padding(spacing::SM)
            .style(styles::icon_button(mode))
            .on_press(Message::SelectChatFilter(ChatFilter::All)),
        button(icon(Icon::MoreVert, 20.0, p.text_secondary))
            .padding(spacing::SM)
            .style(styles::icon_button(mode))
            .on_press(Message::SelectNavTab(NavTab::Settings)),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

    container(
        row![left, space::horizontal(), right]
            .width(Length::Fill)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::LG]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode))
    .into()
}

fn search_pill<'a>(mode: ThemeMode, query: &'a str) -> Element<'a, Message> {
    let p = palette(mode);

    let mut items: Vec<Element<'a, Message>> = vec![
        icon(Icon::Search, 16.0, p.text_secondary).into(),
        text_input("Search or start a new chat", query)
            .on_input(Message::SearchChatsChanged)
            .size(typography::CHAT_PREVIEW)
            .padding(Padding::from([6.0, 4.0]))
            .width(Length::Fill)
            .style(styles::search_input_borderless(mode))
            .into(),
    ];

    if !query.is_empty() {
        items.push(
            button(icon(Icon::Close, 14.0, p.text_secondary))
                .padding(spacing::XS)
                .style(styles::icon_button(mode))
                .on_press(Message::SearchChatsChanged(String::new()))
                .into(),
        );
    }

    container(
        container(
            row(items)
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(layout::SEARCH_BAR_HEIGHT))
        .padding(Padding::from([0.0, spacing::MD]))
        .center_y(Length::Fixed(layout::SEARCH_BAR_HEIGHT))
        .style(styles::search_pill_box(mode)),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: spacing::MD,
        bottom: spacing::SM,
        left: spacing::MD,
    })
    .into()
}

fn filter_chips_row<'a>(mode: ThemeMode, active: ChatFilter) -> Element<'a, Message> {
    let chips = [
        (ChatFilter::All, "All"),
        (ChatFilter::Unread, "Unread"),
        (ChatFilter::Favorites, "Favorites"),
        (ChatFilter::Groups, "Groups"),
    ];

    let items: Vec<Element<'a, Message>> = chips
        .into_iter()
        .map(|(filter, label)| {
            let is_active = active == filter;
            button(
                text(label)
                    .size(typography::FILTER_CHIP)
                    .font(if is_active {
                        FONT_SEMIBOLD
                    } else {
                        FONT_MEDIUM
                    }),
            )
            .padding(Padding::from([5.0, 12.0]))
            .style(styles::filter_chip(mode, is_active))
            .on_press(Message::SelectChatFilter(filter))
            .into()
        })
        .collect();

    container(row(items).spacing(spacing::SM).align_y(Alignment::Center))
        .width(Length::Fill)
        .padding(Padding {
            top: 0.0,
            right: spacing::MD,
            bottom: spacing::SM,
            left: spacing::MD,
        })
        .into()
}

fn archived_banner_row<'a>(mode: ThemeMode, count: u32) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        button(
            row![
                container(icon(Icon::Archived, 18.0, p.accent))
                    .width(Length::Fixed(32.0))
                    .center_x(Length::Fixed(32.0)),
                text("Archived")
                    .size(typography::SECTION_TITLE)
                    .font(FONT_MEDIUM)
                    .color(p.text_primary),
                space::horizontal(),
                text(count.to_string())
                    .size(typography::CHAT_TIME)
                    .font(FONT_SEMIBOLD)
                    .color(p.accent),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([10.0, spacing::MD]))
        .style(styles::archived_banner(mode))
        .on_press(Message::SelectNavTab(NavTab::Archived)),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: spacing::SM,
        bottom: spacing::XS,
        left: spacing::SM,
    })
    .into()
}

fn chat_row_item<'a>(
    mode: ThemeMode,
    chat: &'a ChatSummary,
    selected: bool,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let avatar_core = avatar_badge(
        mode,
        chat.title.as_ref(),
        chat.id.avatar_color_index(),
        layout::AVATAR_ROW,
        16.0,
    );

    let avatar: Element<'a, Message> = if matches!(chat.presence, PresenceState::Online) {
        stack![
            avatar_core,
            container(
                container(space())
                    .width(Length::Fixed(12.0))
                    .height(Length::Fixed(12.0))
                    .style(styles::online_dot(mode)),
            )
            .width(Length::Fixed(layout::AVATAR_ROW))
            .height(Length::Fixed(layout::AVATAR_ROW))
            .align_x(Horizontal::Right)
            .align_y(Vertical::Bottom),
        ]
        .width(Length::Fixed(layout::AVATAR_ROW))
        .height(Length::Fixed(layout::AVATAR_ROW))
        .into()
    } else {
        avatar_core
    };

    let time_color = if chat.unread_count > 0 {
        p.accent
    } else {
        p.text_secondary
    };

    let top_line = row![
        text(truncate_single_line(chat.title.as_ref(), 26))
            .size(typography::CHAT_TITLE)
            .font(FONT_SEMIBOLD)
            .color(p.text_primary)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill),
        text(format_chat_timestamp(chat.last_message_ts, now_ts))
            .size(typography::CHAT_TIME)
            .color(time_color),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let preview_left = chat_preview_segment(mode, chat);

    let mut right_meta: Vec<Element<'a, Message>> = Vec::new();
    if chat.is_muted {
        right_meta.push(icon(Icon::Mute, 14.0, p.text_muted).into());
    }
    if chat.is_pinned {
        right_meta.push(icon(Icon::Pin, 14.0, p.text_muted).into());
    }
    if chat.unread_count > 0 {
        let badge_label = if chat.unread_count > 99 {
            "99+".to_string()
        } else {
            chat.unread_count.to_string()
        };
        let badge_fg = if chat.is_muted {
            p.text_primary
        } else {
            p.on_accent
        };
        let badge_container = container(
            text(badge_label)
                .size(typography::UNREAD_BADGE)
                .font(FONT_BOLD)
                .color(badge_fg),
        )
        .padding(Padding::from([2.0, 6.0]));
        let badge: Element<'a, Message> = if chat.is_muted {
            badge_container
                .style(styles::unread_badge_muted(mode))
                .into()
        } else {
            badge_container.style(styles::unread_badge(mode)).into()
        };
        right_meta.push(badge);
    }

    let bottom_line = row![
        preview_left,
        row(right_meta)
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let row_button = button(
        container(
            row![
                avatar,
                column![top_line, bottom_line]
                    .spacing(spacing::XS)
                    .width(Length::Fill),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(layout::CHAT_ROW_HEIGHT))
        .center_y(Length::Fixed(layout::CHAT_ROW_HEIGHT)),
    )
    .width(Length::Fill)
    .padding(Padding::from([0.0, spacing::MD]))
    .style(styles::chat_row(mode, selected))
    .on_press(Message::SelectChat(chat.id.clone()));

    if !selected {
        return row_button.into();
    }

    let pin_label = if chat.is_pinned { "Unpin" } else { "Pin" };
    let mute_label = if chat.is_muted { "Unmute" } else { "Mute" };
    let archive_label = if chat.is_archived {
        "Unarchive"
    } else {
        "Archive"
    };

    let quick_actions = container(
        row![
            quick_action_chip(
                mode,
                Icon::Pin,
                pin_label,
                chat.is_pinned,
                Message::TogglePinChat(chat.id.clone()),
            ),
            quick_action_chip(
                mode,
                Icon::Mute,
                mute_label,
                chat.is_muted,
                Message::ToggleMuteChat(chat.id.clone()),
            ),
            quick_action_chip(
                mode,
                Icon::Archived,
                archive_label,
                chat.is_archived,
                Message::ToggleArchiveChat(chat.id.clone()),
            ),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .padding(Padding {
        top: spacing::XXS,
        right: spacing::MD,
        bottom: spacing::XS,
        left: 64.0,
    });

    column![row_button, quick_actions]
        .width(Length::Fill)
        .into()
}

fn quick_action_chip<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    active: bool,
    msg: Message,
) -> Element<'a, Message> {
    let p = palette(mode);
    let fg = if active {
        p.filter_active_fg
    } else {
        p.text_secondary
    };
    button(
        row![icon(kind, 12.0, fg), text(label).size(11.5).color(fg),]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
    )
    .padding(Padding::from([3.0, 8.0]))
    .style(styles::filter_chip(mode, active))
    .on_press(msg)
    .into()
}

fn chat_preview_segment<'a>(mode: ThemeMode, chat: &'a ChatSummary) -> Element<'a, Message> {
    let p = palette(mode);

    match &chat.presence {
        PresenceState::Typing { sender } => {
            let label = match sender.as_deref() {
                Some(name) if !name.is_empty() => format!("{name} is typing..."),
                _ => "typing...".to_string(),
            };
            return text(truncate_single_line(&label, 30))
                .size(typography::CHAT_PREVIEW)
                .font(FONT_MEDIUM)
                .color(p.accent)
                .wrapping(text::Wrapping::None)
                .width(Length::Fill)
                .into();
        }
        PresenceState::RecordingAudio { sender } => {
            let label = match sender.as_deref() {
                Some(name) if !name.is_empty() => format!("{name} is recording audio..."),
                _ => "recording audio...".to_string(),
            };
            return text(truncate_single_line(&label, 30))
                .size(typography::CHAT_PREVIEW)
                .font(FONT_MEDIUM)
                .color(p.accent)
                .wrapping(text::Wrapping::None)
                .width(Length::Fill)
                .into();
        }
        PresenceState::Unknown | PresenceState::Online | PresenceState::LastSeen(_) => {}
    }

    let mut parts: Vec<Element<'a, Message>> = Vec::new();

    if chat.last_message_from_me
        && let Some(receipt) = chat.last_message_receipt
    {
        match receipt {
            ReceiptStatus::Pending => {
                parts.push(icon(Icon::Clock, 13.0, p.text_muted).into());
            }
            ReceiptStatus::Sent => {
                parts.push(icon(Icon::CheckSingle, 14.0, p.text_secondary).into());
            }
            ReceiptStatus::Delivered => {
                parts.push(icon(Icon::CheckDouble, 15.0, p.text_secondary).into());
            }
            ReceiptStatus::Read | ReceiptStatus::Played => {
                parts.push(icon(Icon::CheckDouble, 15.0, p.tick_read).into());
            }
            ReceiptStatus::Failed => {
                parts.push(
                    text("!")
                        .size(typography::CHAT_TIME)
                        .font(FONT_BOLD)
                        .color(p.danger)
                        .into(),
                );
            }
        }
    }

    if let Some(tag) = chat.last_message_media_tag {
        let media_icon = match tag {
            MediaBadge::Image | MediaBadge::Sticker => Icon::Image,
            MediaBadge::Video => Icon::Video,
            MediaBadge::Audio => Icon::Audio,
            MediaBadge::VoiceNote => Icon::Mic,
            MediaBadge::Document | MediaBadge::Contact | MediaBadge::Location => Icon::Document,
            MediaBadge::Poll => Icon::Poll,
            MediaBadge::Deleted => Icon::Block,
        };
        parts.push(icon(media_icon, 13.0, p.text_secondary).into());
    }

    let preview = if chat.last_message_preview.is_empty() {
        default_media_label(chat.last_message_media_tag)
    } else {
        truncate_single_line(&chat.last_message_preview, 28)
    };

    parts.push(
        text(preview)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill)
            .into(),
    );

    row(parts)
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
}

fn default_media_label(tag: Option<MediaBadge>) -> String {
    match tag {
        Some(MediaBadge::Image) => "Photo".to_string(),
        Some(MediaBadge::Video) => "Video".to_string(),
        Some(MediaBadge::Audio) => "Audio".to_string(),
        Some(MediaBadge::VoiceNote) => "Voice message".to_string(),
        Some(MediaBadge::Document) => "Document".to_string(),
        Some(MediaBadge::Sticker) => "Sticker".to_string(),
        Some(MediaBadge::Poll) => "Poll".to_string(),
        Some(MediaBadge::Location) => "Location".to_string(),
        Some(MediaBadge::Contact) => "Contact".to_string(),
        Some(MediaBadge::Deleted) => "This message was deleted".to_string(),
        None => String::new(),
    }
}

pub(super) fn filter_chats<'a>(
    chats: &'a [ChatSummary],
    archived_only: bool,
    filter: ChatFilter,
    query: &str,
) -> Vec<&'a ChatSummary> {
    let needle = query.trim().to_lowercase();
    chats
        .iter()
        .filter(|chat| chat.is_archived == archived_only)
        .filter(|chat| {
            if archived_only {
                return true;
            }
            match filter {
                ChatFilter::All => true,
                ChatFilter::Unread => chat.unread_count > 0,
                ChatFilter::Favorites => chat.is_favorite,
                ChatFilter::Groups => chat.is_group,
            }
        })
        .filter(|chat| {
            if needle.is_empty() {
                return true;
            }
            chat.title.to_lowercase().contains(&needle)
                || chat.last_message_preview.to_lowercase().contains(&needle)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatId;
    use std::sync::Arc;

    fn sample_chat(
        id: &str,
        title: &str,
        is_group: bool,
        is_archived: bool,
        is_favorite: bool,
        unread: u32,
    ) -> ChatSummary {
        ChatSummary {
            id: ChatId::new(id),
            title: Arc::from(title),
            is_group,
            is_archived,
            is_pinned: false,
            is_muted: false,
            mute_until_ts: None,
            is_favorite,
            is_locked: false,
            unread_count: unread,
            last_message_preview: "hello world".to_string(),
            last_message_ts: 1_700_000_000,
            last_message_from_me: false,
            last_message_receipt: None,
            last_message_media_tag: None,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
        }
    }

    #[test]
    fn filter_chats_respects_archive_chips_and_search() {
        let chats = vec![
            sample_chat("1@s.whatsapp.net", "Elena Lin", false, false, true, 0),
            sample_chat("2@g.us", "Rust Core Team", true, false, false, 3),
            sample_chat("3@s.whatsapp.net", "Old Thread", false, true, false, 1),
        ];

        assert_eq!(filter_chats(&chats, false, ChatFilter::All, "").len(), 2);
        assert_eq!(filter_chats(&chats, true, ChatFilter::All, "").len(), 1);
        assert_eq!(filter_chats(&chats, false, ChatFilter::Unread, "").len(), 1);
        assert_eq!(
            filter_chats(&chats, false, ChatFilter::Favorites, "").len(),
            1
        );
        assert_eq!(filter_chats(&chats, false, ChatFilter::Groups, "").len(), 1);
        assert_eq!(
            filter_chats(&chats, false, ChatFilter::All, "elena").len(),
            1
        );
    }
}
