use super::avatar::{AvatarSubject, avatar};
use super::connection_banner::connection_banner;
use super::ellipsis::ellipsis;
use super::menus;
use super::popover::{Anchor, popover};
use super::rich_text as formatting;
use super::{FONT_BOLD, FONT_MEDIUM, format_chat_timestamp, header_button};
use crate::backend::api::ChatList;
use crate::model::{
    ChatFilter, ChatSummary, Confirmation, MediaBadge, NavTab, Popup, PresenceState, ReceiptStatus,
    ThemeMode, Withheld,
};
use crate::state::chats::ChatsAction;
use crate::state::{AppState, CHAT_SEARCH_ID, Message};
use crate::theme::{
    ChatsToolbarPalette, Icon, chats_toolbar, icon, layout, palette, spacing, styles, typography,
};
use iced::widget::{
    button, column, container, hover, rich_text, row, scrollable, space, span, text, text_input,
};
use iced::{Alignment, Element, Length, Padding};

const CHEVRON_SIZE: f32 = 20.0;
const CHEVRON_BOTTOM_INSET: f32 = 14.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let is_archived_view = state.nav_tab == NavTab::Archived;
    let now_ts = wacore::time::now_secs();

    let header = header_bar(
        mode,
        *chats_toolbar(mode, state.account_kind),
        is_archived_view,
        state.popup == Popup::ListMenu,
        state.motion.menu(),
    );
    let search_bar = search_pill(mode, &state.search_query, !is_archived_view);

    let mut top_items: Vec<Element<'_, Message>> = vec![header, search_bar];
    top_items.extend(connection_banner(state));

    if !is_archived_view {
        top_items.push(filter_chips_row(state));
    }
    if is_archived_view && let Some(unarchive_chats) = state.unarchive_chats {
        top_items.push(archive_note(mode, unarchive_chats));
    }

    if !is_archived_view
        && state.search_query.trim().is_empty()
        && let Some(banner) = state.archived_banner()
    {
        top_items.push(archived_banner_row(mode, banner.display_count));
    }

    let visible_chats = state.visible_chats();

    let list_body: Element<'_, Message> = if visible_chats.is_empty() {
        let empty_text = if !state.search_query.trim().is_empty() {
            "No chats match your search"
        } else if is_archived_view {
            "No archived chats"
        } else if state.selected_list().is_some() {
            "No chats in this list"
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
        let footer = state
            .search_query
            .trim()
            .is_empty()
            .then(|| encryption_footer(mode));
        let rows: Vec<Element<'_, Message>> = visible_chats
            .into_iter()
            .map(|chat| {
                let selected = state.active_chat_id.as_ref() == Some(&chat.id);
                let menu_open = matches!(&state.popup, Popup::ChatRowMenu(id) if *id == chat.id);
                popover(
                    chat_row_item(mode, chat, state.draft_of(&chat.id), selected, now_ts),
                    menu_open.then(|| {
                        let saved = state.contact_saved(&chat.id);
                        menus::menu_panel(
                            mode,
                            menus::row_entries(chat, saved),
                            state.motion.menu(),
                        )
                    }),
                    Anchor::Cursor,
                    menus::MENU_WIDTH,
                )
                .reveal(state.motion.menu())
                .on_right_click(Message::TogglePopup(Popup::ChatRowMenu(chat.id.clone())))
                .into()
            })
            .chain(footer)
            .collect();

        scrollable(
            column(rows)
                .spacing(spacing::XS)
                .padding(Padding::from([spacing::XS, layout::CHAT_LIST_INSET]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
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

fn header_bar<'a>(
    mode: ThemeMode,
    toolbar: ChatsToolbarPalette,
    is_archived: bool,
    menu_open: bool,
    menu_reveal: f32,
) -> Element<'a, Message> {
    let p = palette(mode);

    let left: Element<'a, Message> = if is_archived {
        row![
            header_button(Icon::Back, p.text_primary)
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
        text("WhatsApp")
            .size(typography::PANEL_HEADER)
            .font(FONT_BOLD)
            .color(toolbar.title)
            .into()
    };

    let right = (!is_archived).then(|| {
        row![
            Element::from(
                popover(
                    header_button(Icon::MoreVert, p.text_primary)
                        .style(styles::rail_icon_button(mode, menu_open))
                        .on_press(Message::TogglePopup(Popup::ListMenu)),
                    menu_open.then(|| menus::menu_panel(mode, menus::list_entries(), menu_reveal)),
                    Anchor::BelowLeft,
                    menus::MENU_WIDTH,
                )
                .reveal(menu_reveal)
            ),
            header_button(Icon::NewChat, toolbar.button_fg)
                .style(styles::new_chat_button(mode, toolbar))
                .on_press(Message::SelectNavTab(NavTab::NewChat)),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
    });

    container(
        row![left, space::horizontal()]
            .push(right)
            .width(Length::Fill)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, layout::SIDE_PANEL_INSET]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode))
    .into()
}

fn search_pill<'a>(mode: ThemeMode, query: &'a str, show_filters: bool) -> Element<'a, Message> {
    let p = palette(mode);

    let mut items: Vec<Element<'a, Message>> = vec![
        icon(Icon::Search, 20.0, p.text_secondary).into(),
        text_input("Search or start a new chat", query)
            .id(CHAT_SEARCH_ID)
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
                .spacing(6.0)
                .align_y(Alignment::Center)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(layout::SEARCH_BAR_HEIGHT))
        .padding(Padding::from([0.0, 18.0]))
        .center_y(Length::Fixed(layout::SEARCH_BAR_HEIGHT))
        .style(styles::search_pill_box(mode)),
    )
    .width(Length::Fill)
    .padding(Padding {
        // Chats starts the 40px search field 2px below the header, then leaves 10px to filters.
        top: if show_filters { 2.0 } else { 0.0 },
        right: layout::SIDE_PANEL_INSET,
        bottom: spacing::SM + if show_filters { 2.0 } else { 0.0 },
        left: layout::SIDE_PANEL_INSET,
    })
    .into()
}

fn chip<'a>(
    mode: ThemeMode,
    toolbar: ChatsToolbarPalette,
    content: impl Into<Element<'a, Message>>,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    button(container(content).center_y(Length::Fill))
        .height(Length::Fixed(layout::FILTER_CHIP_HEIGHT))
        .padding(Padding::from([0.0, spacing::MD]))
        .style(styles::chats_filter_chip(mode, toolbar, active))
        .on_press(on_press)
        .into()
}

fn chip_label<'a>(label: String) -> Element<'a, Message> {
    text(label)
        .size(typography::FILTER_CHIP)
        .font(FONT_MEDIUM)
        .shaping(text::Shaping::Advanced)
        .wrapping(text::Wrapping::None)
        .into()
}

fn list_filter_entries(lists: &[ChatList], selected: Option<&ChatList>) -> Vec<menus::MenuEntry> {
    let choices = lists.iter().map(|list| {
        let kind = if selected.is_some_and(|current| current.id == list.id) {
            Icon::CheckSingle
        } else {
            Icon::Chats
        };
        menus::MenuEntry::new(
            kind,
            list.name.clone(),
            Message::Chats(ChatsAction::SelectList(Some(list.id.clone()))),
        )
    });
    let clear = selected.map(|_| {
        menus::MenuEntry::new(
            Icon::Close,
            "All chats",
            Message::Chats(ChatsAction::SelectList(None)),
        )
    });
    let create = menus::MenuEntry::new(
        Icon::Plus,
        "New list",
        Message::Chats(ChatsAction::OpenNewList),
    );
    choices.chain(clear).chain([create]).collect()
}

fn filter_chips_row(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let toolbar = *chats_toolbar(mode, state.account_kind);
    let selected = state.selected_list();
    let unread_chats = state.total_unread;
    let built_in = [
        (ChatFilter::All, "All"),
        (ChatFilter::Unread, "Unread"),
        (ChatFilter::Favorites, "Favorites"),
        (ChatFilter::Groups, "Groups"),
    ]
    .into_iter()
    .map(|(filter, label)| {
        let content: Element<'_, Message> = if filter == ChatFilter::Unread && unread_chats > 0 {
            row![
                chip_label(label.to_string()),
                text(unread_chats.to_string())
                    .size(typography::CHAT_TIME)
                    .font(FONT_MEDIUM)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center)
            .into()
        } else {
            chip_label(label.to_string())
        };
        chip(
            mode,
            toolbar,
            content,
            selected.is_none() && state.chat_filter == filter,
            Message::SelectChatFilter(filter),
        )
    });

    let list_chip = selected.map(|list| {
        let menu_open = matches!(&state.popup, Popup::ListChipMenu(id) if *id == list.id);
        let entries = || {
            vec![
                menus::MenuEntry::new(
                    Icon::Edit,
                    "Edit list",
                    Message::Chats(ChatsAction::OpenEditList(list.id.clone())),
                ),
                menus::MenuEntry::new(
                    Icon::Trash,
                    "Delete list",
                    Message::RequestConfirm(Confirmation::DeleteList(list.id.clone())),
                )
                .danger(),
            ]
        };
        popover(
            chip(
                mode,
                toolbar,
                chip_label(list.name.clone()),
                true,
                Message::Chats(ChatsAction::SelectList(None)),
            ),
            menu_open.then(|| menus::menu_panel(mode, entries(), state.motion.menu())),
            Anchor::Cursor,
            menus::MENU_WIDTH,
        )
        .reveal(state.motion.menu())
        .on_right_click(Message::TogglePopup(Popup::ListChipMenu(list.id.clone())))
        .into()
    });

    let open = state.popup == Popup::ListFilter;
    let more = popover(
        chip(
            mode,
            toolbar,
            icon(Icon::Plus, 16.0, palette(mode).text_secondary),
            open,
            Message::TogglePopup(Popup::ListFilter),
        ),
        open.then(|| {
            menus::menu_panel(
                mode,
                list_filter_entries(&state.library.lists, selected),
                state.motion.menu(),
            )
        }),
        Anchor::BelowRight,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu());

    let chips = built_in.chain(list_chip).chain([more.into()]);

    container(
        row(chips)
            .spacing(spacing::SM)
            .align_y(Alignment::Center)
            .wrap(),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: layout::SIDE_PANEL_INSET,
        bottom: spacing::SM,
        left: layout::SIDE_PANEL_INSET,
    })
    .into()
}

fn archived_banner_row<'a>(mode: ThemeMode, count: Option<u32>) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        button(
            row![
                container(icon(Icon::Archived, 18.0, p.text_secondary))
                    .width(Length::Fixed(layout::AVATAR_ROW))
                    .center_x(Length::Fixed(layout::AVATAR_ROW)),
                text("Archived")
                    .size(typography::SECTION_TITLE)
                    .color(p.text_primary),
                space::horizontal(),
            ]
            .push(count.map(|count| {
                text(count.to_string())
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary)
            }))
            .spacing(layout::CHAT_ROW_AVATAR_GAP)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding {
            top: 10.0,
            right: layout::CHAT_ROW_TRAILING,
            bottom: 10.0,
            left: layout::CHAT_ROW_LEADING,
        })
        .style(styles::archived_banner(mode))
        .on_press(Message::SelectNavTab(NavTab::Archived)),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: layout::CHAT_LIST_INSET,
        bottom: spacing::XS,
        left: layout::CHAT_LIST_INSET,
    })
    .into()
}

fn chat_row_item<'a>(
    mode: ThemeMode,
    chat: &'a ChatSummary,
    draft: Option<&'a str>,
    selected: bool,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let row_avatar = avatar(
        mode,
        AvatarSubject::of_summary(chat),
        chat.avatar_path.as_deref(),
        layout::AVATAR_ROW,
    );

    let unread = chat.unread_count > 0;
    let muted = chat.is_muted_at(now_ts);
    let timestamp_color = if unread && !muted {
        p.accent
    } else {
        p.text_secondary
    };
    let top_line = row![
        ellipsis(&chat.title, typography::CHAT_TITLE, p.text_primary),
        text(format_chat_timestamp(chat.last_message_ts, now_ts))
            .size(typography::CHAT_TIME)
            .color(timestamp_color)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let bottom_line = row![
        chat_preview_segment(mode, chat, draft),
        row(trailing_meta(mode, chat, muted))
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let card = button(
        container(
            row![
                row_avatar,
                column![top_line, bottom_line]
                    .spacing(spacing::XS)
                    .width(Length::Fill),
            ]
            .spacing(layout::CHAT_ROW_AVATAR_GAP)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(layout::CHAT_ROW_HEIGHT))
        .center_y(Length::Fixed(layout::CHAT_ROW_HEIGHT)),
    )
    .width(Length::Fill)
    .padding(Padding {
        top: 0.0,
        right: layout::CHAT_ROW_TRAILING,
        bottom: 0.0,
        left: layout::CHAT_ROW_LEADING,
    })
    .style(styles::chat_row(mode, selected))
    .on_press(Message::SelectChat(chat.id.clone()));

    hover(card, hover_actions(mode, chat, selected, muted))
}

fn trailing_meta<'a>(
    mode: ThemeMode,
    chat: &ChatSummary,
    muted: bool,
) -> Vec<Element<'a, Message>> {
    let p = palette(mode);
    let muted_icon = muted.then(|| Element::from(icon(Icon::Mute, 14.0, p.text_muted)));
    let pinned = chat
        .is_pinned
        .then(|| Element::from(icon(Icon::Pin, 14.0, p.text_muted)));
    let unread = (chat.unread_count > 0).then(|| unread_badge(mode, chat, muted));
    [muted_icon, pinned, unread].into_iter().flatten().collect()
}

fn unread_badge<'a>(mode: ThemeMode, chat: &ChatSummary, muted: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let label = if chat.unread_count > 99 {
        "99+".to_string()
    } else {
        chat.unread_count.to_string()
    };
    let foreground = if muted { p.text_primary } else { p.on_accent };
    let badge = container(
        text(label)
            .size(typography::UNREAD_BADGE)
            .font(FONT_BOLD)
            .color(foreground),
    )
    .center_x(Length::Shrink)
    .center_y(Length::Fixed(20.0))
    .padding(Padding::from([0.0, 6.0]));
    if muted {
        badge.style(styles::unread_badge_muted(mode)).into()
    } else {
        badge.style(styles::unread_badge(mode)).into()
    }
}

/// Floats over the end of the preview line, so hovering never moves the row.
fn hover_actions<'a>(
    mode: ThemeMode,
    chat: &ChatSummary,
    selected: bool,
    muted: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let chevron = button(icon(Icon::ChevronDown, CHEVRON_SIZE, p.text_secondary))
        .padding(0)
        .style(styles::text_link_button(mode))
        .on_press(Message::TogglePopup(Popup::ChatRowMenu(chat.id.clone())));
    let cluster = container(
        row(trailing_meta(mode, chat, muted))
            .push(chevron)
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
    )
    .padding(Padding::ZERO.left(spacing::XS))
    .style(styles::chat_row_hover_cluster(mode, selected));

    container(cluster)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(
            Padding::ZERO
                .right(spacing::SM)
                .bottom(CHEVRON_BOTTOM_INSET),
        )
        .into()
}

fn encryption_footer<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    let notice = rich_text![
        span("Your personal messages are "),
        span("end-to-end encrypted").color(p.accent),
    ]
    .on_link_click(iced::never)
    .size(typography::CHAT_TIME)
    .color(p.text_secondary);

    container(
        row![icon(Icon::Lock, 12.0, p.text_secondary), notice]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .padding(spacing::LG)
    .into()
}

/// The sentence WA Web puts over the archived chats once the phone has synced the setting.
fn archive_note<'a>(mode: ThemeMode, unarchive_chats: bool) -> Element<'a, Message> {
    let p = palette(mode);
    let lead = if unarchive_chats {
        "These chats are unarchived when new messages are received. To change this experience, go to "
    } else {
        "These chats stay archived when new messages are received. To change this experience, go to "
    };
    let note = rich_text![
        span(lead),
        span("Settings > Chats").font(FONT_MEDIUM),
        span(" on your phone."),
    ]
    .on_link_click(iced::never)
    .size(typography::CHAT_PREVIEW)
    .color(p.text_secondary);
    container(note)
        .width(Length::Fill)
        .padding(Padding::from([0.0, layout::SIDE_PANEL_INSET]).bottom(spacing::SM))
        .into()
}

fn chat_preview_segment<'a>(
    mode: ThemeMode,
    chat: &'a ChatSummary,
    draft: Option<&'a str>,
) -> Element<'a, Message> {
    let p = palette(mode);

    let activity = match &chat.presence {
        PresenceState::Typing { sender } => Some(match sender.as_deref() {
            Some(name) if !name.is_empty() => format!("{name} is typing..."),
            _ => "typing...".to_string(),
        }),
        PresenceState::RecordingAudio { sender } => Some(match sender.as_deref() {
            Some(name) if !name.is_empty() => format!("{name} is recording audio..."),
            _ => "recording audio...".to_string(),
        }),
        PresenceState::Unknown | PresenceState::Online | PresenceState::LastSeen(_) => None,
    };
    if let Some(label) = activity {
        return ellipsis(&label, typography::CHAT_PREVIEW, p.accent)
            .font(FONT_MEDIUM)
            .into();
    }

    if let Some(draft) = draft {
        return row![
            text("Draft:")
                .size(typography::CHAT_PREVIEW)
                .font(FONT_MEDIUM)
                .color(p.accent)
                .wrapping(text::Wrapping::None),
            ellipsis(
                &formatting::plain(draft),
                typography::CHAT_PREVIEW,
                p.text_secondary
            ),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into();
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
            MediaBadge::Passcode => Icon::Key,
        };
        parts.push(icon(media_icon, 13.0, p.text_secondary).into());
    }

    let preview = if chat.last_message_preview.is_empty() {
        default_media_label(chat.last_message_media_tag)
    } else {
        formatting::plain(&chat.last_message_preview)
    };

    parts.push(ellipsis(&preview, typography::CHAT_PREVIEW, p.text_secondary).into());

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
        Some(MediaBadge::Passcode) => Withheld::OneTimePasscode.label().to_string(),
        None => String::new(),
    }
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
            identity: Default::default(),
        }
    }

    #[test]
    fn hover_chevron_opens_the_row_menu_and_the_rest_of_the_row_selects_the_chat() {
        let chat = sample_chat("1@s.whatsapp.net", "Elena Lin", false, false, false, 2);
        let click = |at: iced::Point| {
            let mut ui =
                iced_test::simulator(chat_row_item(ThemeMode::Dark, &chat, None, false, 0));
            ui.point_at(at);
            let _ = ui.simulate(iced_test::simulator::click());
            ui.into_messages().collect::<Vec<_>>()
        };

        let chevron = click(iced::Point::new(1002.0, 48.0));
        assert!(
            matches!(
                chevron.as_slice(),
                [Message::TogglePopup(Popup::ChatRowMenu(id))] if *id == chat.id
            ),
            "{chevron:?}"
        );

        let body = click(iced::Point::new(200.0, 36.0));
        assert!(
            matches!(body.as_slice(), [Message::SelectChat(id)] if *id == chat.id),
            "{body:?}"
        );
    }

    #[test]
    fn chats_search_has_a_two_pixel_top_inset_without_changing_archived_search() {
        let (mut state, _) = crate::views::test_state("chat_list_search_geometry");
        let search_y = |state: &AppState| {
            iced_test::simulator(view(state))
                .find(iced::widget::Id::new(CHAT_SEARCH_ID))
                .expect("chat search")
                .bounds()
                .y
        };
        state.nav_tab = NavTab::Chats;
        let chats_y = search_y(&state);
        state.nav_tab = NavTab::Archived;
        assert_eq!(chats_y, search_y(&state) + 2.0);
    }

    #[test]
    fn a_custom_list_narrows_the_chat_list_until_a_built_in_chip_is_chosen() {
        let (mut state, _) = crate::views::test_state("chat_list_filter");
        let chosen = state.visible_chats()[1].clone();
        let excluded = state.visible_chats()[0].clone();
        let _ = state.update(Message::Chats(ChatsAction::OpenNewList));
        let _ = state.update(Message::Chats(ChatsAction::ListNameChanged("Crew".into())));
        let _ = state.update(Message::Chats(ChatsAction::CreateList));
        let list_id = state.library.lists[0].id.clone();
        let _ = state.update(Message::Chats(ChatsAction::SetListMembership {
            list_id: list_id.clone(),
            chat_id: chosen.id.clone(),
            member: true,
        }));
        let _ = state.update(Message::Chats(ChatsAction::SelectList(Some(list_id))));

        let shows = |state: &AppState, chat: &ChatSummary| {
            iced_test::simulator(view(state))
                .find(chat.title.as_ref())
                .is_ok()
        };
        assert!(shows(&state, &chosen));
        assert!(!shows(&state, &excluded));

        let mut ui = iced_test::simulator(view(&state));
        ui.click("All").expect("the All chip");
        for message in ui.into_messages().collect::<Vec<_>>() {
            let _ = state.update(message);
        }
        assert!(shows(&state, &excluded));
    }

    // Inspect the actual decimal text in the Archived banner's layout row,
    // not an unrelated active-chat unread badge with the same value.
    struct ArchiveBadgeAt(iced::Rectangle);

    impl iced_test::Selector for ArchiveBadgeAt {
        type Output = u32;

        fn select(
            &mut self,
            candidate: iced_test::selector::Candidate<'_>,
        ) -> Option<Self::Output> {
            match candidate {
                iced_test::selector::Candidate::Text {
                    bounds, content, ..
                } if (bounds.center_y() - self.0.center_y()).abs() < 2.0
                    && bounds.x >= self.0.x + self.0.width =>
                {
                    content.parse().ok()
                }
                _ => None,
            }
        }

        fn description(&self) -> String {
            String::from("numeric text beside the Archived label")
        }
    }

    // Outer option is the banner's presence, inner is its numeric badge.
    fn observed_archive_banner(state: &AppState) -> Option<Option<u32>> {
        let mut ui = iced_test::simulator(view(state));
        let label = ui.find("Archived").ok()?;
        Some(ui.find(ArchiveBadgeAt(label.bounds())).ok())
    }

    fn enter_archived(state: &mut AppState) {
        assert_eq!(state.nav_tab, NavTab::Chats);
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(view(state));
            ui.click("Archived").expect("click actual Archived banner");
            ui.into_messages().collect()
        };
        assert!(matches!(
            messages.as_slice(),
            [Message::SelectNavTab(NavTab::Archived)]
        ));
        for message in messages {
            let _ = state.update(message);
        }
        assert_eq!(state.nav_tab, NavTab::Archived);
    }

    fn archive_menu_action(state: &mut AppState, id: &ChatId, label: &str) {
        // Use the actual menu widget and its PopupAction emitted for this
        // fixture row. This avoids depending on a simulated popover anchor.
        // No real backend is attached.
        let messages: Vec<_> = {
            let chat = state.chats.iter().find(|chat| &chat.id == id).unwrap();
            let menu =
                menus::menu_panel(state.theme_mode, menus::row_entries(chat, Some(true)), 1.0);
            let mut ui = iced_test::simulator(menu);
            ui.click(label).expect(label);
            ui.into_messages().collect()
        };
        assert!(matches!(messages.as_slice(), [Message::PopupAction(_)]));
        for message in messages {
            let _ = state.update(message);
        }
    }

    fn seed_three_archives(state: &mut AppState) -> (ChatId, ChatId, ChatId) {
        use crate::state::demo_seed::{CHAT_COURIER, CHAT_OLD_APT, CHAT_PRIYA};
        let old = ChatId::from(CHAT_OLD_APT);
        let courier = ChatId::from(CHAT_COURIER);
        let read = ChatId::from(CHAT_PRIYA);
        // The complete synthetic dataset has two archived read chats.
        assert_eq!(state.archived_count, 2);
        assert!(state.backend.is_none());
        assert!(
            state
                .chats
                .iter()
                .any(|row| row.id == read && row.unread_count == 0)
        );
        archive_menu_action(state, &read, "Archive chat");
        assert_eq!(state.archived_count, 3);
        for row in &mut state.chats {
            if row.id == old {
                row.unread_count = 3;
            } else if row.id == courier {
                row.unread_count = 2;
            }
        }
        (old, courier, read)
    }

    #[test]
    fn demo_all_read_archives_have_no_number_but_are_reachable() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_all_read",
            ThemeMode::Dark,
            false,
        );
        assert_eq!(state.archived_count, 2);
        assert_eq!(observed_archive_banner(&state), Some(None));
        enter_archived(&mut state);
        assert_eq!(state.visible_chats().len(), 2);
        assert!(
            state
                .visible_chats()
                .iter()
                .all(|row| row.is_archived && row.unread_count == 0)
        );
    }

    #[test]
    fn demo_archive_banner_counts_eligible_chats_not_messages_or_all_rows() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_unread_conversations",
            ThemeMode::Light,
            false,
        );
        let active_unread = state.total_unread;
        let (old, courier, read) = seed_three_archives(&mut state);
        assert_eq!(state.total_unread, active_unread);
        assert!(
            state
                .chats
                .iter()
                .any(|row| !row.is_archived && row.unread_count > 0)
        );
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
        enter_archived(&mut state);
        let rows = state.visible_chats();
        let unread = |id: &ChatId| rows.iter().find(|row| &row.id == id).unwrap().unread_count;
        assert_eq!([unread(&old), unread(&courier), unread(&read)], [3, 2, 0]);
    }

    #[test]
    fn demo_archive_banner_tracks_read_and_archive_menu_actions_without_global_count_drift() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_actions",
            ThemeMode::Dark,
            false,
        );
        let (old, courier, _) = seed_three_archives(&mut state);
        let active_unread = state.total_unread;
        enter_archived(&mut state);
        archive_menu_action(&mut state, &old, "Mark as read");
        assert_eq!(state.total_unread, active_unread);
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(observed_archive_banner(&state), Some(Some(1)));

        enter_archived(&mut state);
        archive_menu_action(&mut state, &old, "Mark as unread");
        assert_eq!(state.total_unread, active_unread);
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));

        enter_archived(&mut state);
        archive_menu_action(&mut state, &courier, "Unarchive chat");
        assert_eq!(state.total_unread, active_unread + 1);
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(observed_archive_banner(&state), Some(Some(1)));
        archive_menu_action(&mut state, &courier, "Archive chat");
        assert_eq!(state.total_unread, active_unread);
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));

        enter_archived(&mut state);
        archive_menu_action(&mut state, &old, "Mark as read");
        archive_menu_action(&mut state, &courier, "Mark as read");
        assert_eq!(state.total_unread, active_unread);
        let _ = state.update(Message::SelectNavTab(NavTab::Chats));
        assert_eq!(state.archived_count, 3);
        assert_eq!(observed_archive_banner(&state), Some(None));
        assert!(state.backend.is_none());
    }

    #[test]
    fn demo_archive_banner_suppresses_locked_only_and_counts_only_unlocked_archives() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_lock_fixture",
            ThemeMode::Light,
            false,
        );
        let courier = ChatId::from(crate::state::demo_seed::CHAT_COURIER);
        for row in state.chats.iter_mut().filter(|row| row.is_archived) {
            row.is_locked = true;
            row.unread_count = 3;
        }
        assert_eq!(state.archived_count, 2);
        assert_eq!(observed_archive_banner(&state), None);
        let row = state
            .chats
            .iter_mut()
            .find(|row| row.id == courier)
            .unwrap();
        row.is_locked = false;
        row.unread_count = 0;
        assert_eq!(observed_archive_banner(&state), Some(None));
        state
            .chats
            .iter_mut()
            .find(|row| row.id == courier)
            .unwrap()
            .unread_count = 2;
        assert_eq!(observed_archive_banner(&state), Some(Some(1)));
        // This is a banner-only fixture, not a lock-screen or lock-store test.
    }

    #[test]
    fn demo_archive_badge_survives_active_filters_but_search_hides_the_banner() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_filter",
            ThemeMode::Light,
            false,
        );
        seed_three_archives(&mut state);
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(view(&state));
            ui.click("Groups").expect("Groups chip");
            ui.into_messages().collect()
        };
        for message in messages {
            let _ = state.update(message);
        }
        assert_eq!(state.chat_filter, ChatFilter::Groups);
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
        let _ = state.update(Message::SearchChatsChanged(String::from("fixture search")));
        assert_eq!(observed_archive_banner(&state), None);
        let _ = state.update(Message::SearchChatsChanged(String::new()));
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
    }

    fn inject_demo_roster(state: &mut AppState, chats: Vec<ChatSummary>, count: u32) {
        let total_unread = state.total_unread;
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::ChatsLoaded {
                chats,
                archived_count: count,
                total_unread,
                active_pinned_chat_ids: None,
                pin_stamp: None,
            },
        )));
        assert!(state.backend.is_none());
    }

    #[test]
    fn incomplete_projection_with_eligible_archives_cannot_report_unverified_availability() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_partial_roster",
            ThemeMode::Dark,
            false,
        );
        seed_three_archives(&mut state);
        let full = state.chats.clone();
        let unrelated = ChatId::from(crate::state::demo_seed::CHAT_MAYA);
        let mut partial = full.clone();
        partial.retain(|row| row.id != unrelated);
        inject_demo_roster(&mut state, partial, 3);
        assert!(
            state
                .chats
                .iter()
                .any(|row| row.is_archived && !row.is_locked)
        );
        // The incomplete incoming page is not an independent authority for
        // Archive availability. The pane itself has no full lock guard.
        assert_eq!(observed_archive_banner(&state), None);
        inject_demo_roster(&mut state, full, 3);
        // A matching ID list from an unscoped source cannot rearm authority.
        assert_eq!(observed_archive_banner(&state), None);
    }

    #[test]
    fn observed_duplicate_demo_roster_retires_numeric_and_availability_authority() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_duplicate_fixture",
            ThemeMode::Dark,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let full = state.chats.clone();
        state.chats.push(full[0].clone());
        assert_eq!(observed_archive_banner(&state), None);
        let _ = state.update(Message::WindowFocusChanged(false));
        state.chats = full;
        assert_eq!(observed_archive_banner(&state), None);
    }

    #[test]
    fn accepted_full_same_id_demo_roster_cannot_replace_archive_authority() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_same_ids_upstream",
            ThemeMode::Light,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let full = state.chats.clone();
        let mut changed = full.clone();
        let id = ChatId::from(crate::state::demo_seed::CHAT_COURIER);
        changed
            .iter_mut()
            .find(|row| row.id == id)
            .unwrap()
            .unread_count = 0;
        inject_demo_roster(&mut state, changed, 2);
        assert_eq!(
            state
                .chats
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .unread_count,
            0
        );
        assert_eq!(observed_archive_banner(&state), None);
        inject_demo_roster(&mut state, full, 2);
        assert_eq!(observed_archive_banner(&state), None);
    }

    #[test]
    fn accepted_same_id_demo_row_upsert_retires_archive_authority() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_same_id_upsert",
            ThemeMode::Light,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let id = ChatId::from(crate::state::demo_seed::CHAT_COURIER);
        let before = state.chats.iter().find(|row| row.id == id).unwrap().clone();
        let mut changed = before.clone();
        changed.unread_count = 0;
        changed.is_locked = true;
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::ChatUpserted(Box::new(changed)),
        )));
        let row = state.chats.iter().find(|row| row.id == id).unwrap();
        assert_eq!(row.unread_count, 0);
        assert!(row.is_locked);
        assert_eq!(observed_archive_banner(&state), None);
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::ChatUpserted(Box::new(before)),
        )));
        assert_eq!(observed_archive_banner(&state), None);
    }

    #[test]
    fn rejected_foreign_pin_page_and_benign_event_keep_genuine_demo_archive_authority() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_rejected_pin_page",
            ThemeMode::Dark,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let before = state.chats.clone();
        let mut partial = before.clone();
        partial.retain(|row| !row.is_archived);
        let total_unread = state.total_unread;
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::ChatsLoaded {
                chats: partial,
                archived_count: 0,
                total_unread,
                active_pinned_chat_ids: None,
                pin_stamp: Some(crate::model::ChatPinStamp {
                    scope: Arc::new(()),
                    revision: 1,
                }),
            },
        )));
        assert_eq!(state.chats, before);
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
        let stats = state.memory_stats;
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::MemoryStatsUpdated(stats),
        )));
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
    }

    #[test]
    fn demo_owner_loss_and_same_owner_restoration_cannot_rearm_the_archive_badge() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_scope",
            ThemeMode::Dark,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let auth = state.auth.clone();
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::AuthChanged(crate::model::AuthState::Connecting),
        )));
        assert_eq!(observed_archive_banner(&state), None);
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::AuthChanged(auth.clone()),
        )));
        assert_eq!(state.auth, auth);
        assert_eq!(observed_archive_banner(&state), None);

        // The foreign owner case uses exactly the same fictional row IDs.
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_foreign_owner_scope",
            ThemeMode::Dark,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let auth = state.auth.clone();
        let foreign = crate::model::AuthState::Connected {
            self_jid: Arc::from("15550100998@s.whatsapp.net"),
            self_name: String::from("Foreign synthetic owner"),
            self_about: String::new(),
        };
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::AuthChanged(foreign),
        )));
        assert_eq!(observed_archive_banner(&state), None);
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::AuthChanged(auth),
        )));
        assert_eq!(observed_archive_banner(&state), None);
    }

    #[test]
    fn witnessed_fake_receiver_handoff_cannot_rearm_the_archive_badge() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_receiver_scope",
            ThemeMode::Dark,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let (backend, commands) = crate::backend::BackendHandle::with_command_receiver(
            &crate::backend::test_support::temp_dir("archive_banner_fake_receiver"),
        )
        .unwrap();
        state.backend = Some(backend);
        assert_eq!(observed_archive_banner(&state), None);
        assert!(commands.try_recv().is_err(), "view does not send a command");
        // A reducer turn sees the scope change; restoring the field later
        // is not a fresh populated demo initialization.
        let _ = state.update(Message::WindowFocusChanged(false));
        state.backend = None;
        assert_eq!(observed_archive_banner(&state), None);
    }

    #[test]
    fn live_banner_keeps_existing_provided_count_not_partial_demo_roster() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_legacy_live",
            ThemeMode::Dark,
            false,
        );
        let (old, _, _) = seed_three_archives(&mut state);
        state.config.demo_mode = crate::model::DemoMode::Live;
        state.chats.retain(|row| row.id != old);
        state.archived_count = 9;
        let (backend, commands) = crate::backend::BackendHandle::with_command_receiver(
            &crate::backend::test_support::temp_dir("archive_banner_legacy_live_receiver"),
        )
        .unwrap();
        state.backend = Some(backend);
        assert_eq!(observed_archive_banner(&state), Some(Some(9)));
        assert!(
            commands.try_recv().is_err(),
            "legacy rendering remains read-only"
        );
    }

    fn set_two_demo_archives_unread(state: &mut AppState) {
        let old = ChatId::from(crate::state::demo_seed::CHAT_OLD_APT);
        let courier = ChatId::from(crate::state::demo_seed::CHAT_COURIER);
        for row in &mut state.chats {
            if row.id == old {
                row.unread_count = 3;
            } else if row.id == courier {
                row.unread_count = 2;
            }
        }
        assert_eq!(observed_archive_banner(state), Some(Some(2)));
    }

    #[test]
    fn demo_unlisted_chat_history_does_not_hide_a_complete_archive_banner() {
        use crate::model::MessageContent;
        use crate::state::compose::ComposeAction;
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_unlisted_history",
            ThemeMode::Dark,
            false,
        );
        set_two_demo_archives_unread(&mut state);
        let fresh = ChatId::from("15550100999@s.whatsapp.net");
        assert!(state.backend.is_none());
        let _ = state.update(Message::StartChat(
            fresh.clone(),
            Arc::from("Synthetic Noor"),
        ));
        assert_eq!(state.active_chat_id.as_ref(), Some(&fresh));
        assert!(state.chats.iter().all(|row| row.id != fresh));

        // This sends only to the local demo. A poll adds a history entry
        // without yet listing the new contact, so history-key equality is
        // not a valid witness for the complete listed roster.
        for action in [
            ComposeAction::OpenPoll,
            ComposeAction::PollQuestionChanged(String::from("Fixture poll")),
            ComposeAction::PollOptionChanged(0, String::from("A")),
            ComposeAction::PollOptionChanged(1, String::from("B")),
            ComposeAction::SubmitPoll,
        ] {
            let _ = state.update(Message::Compose(action));
        }
        assert!(matches!(
            state.messages.last().map(|m| &m.content),
            Some(MessageContent::Poll { .. })
        ));
        assert!(state.chats.iter().all(|row| row.id != fresh));
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));

        crate::views::test_support::send_text(&mut state, "List this local fixture");
        assert!(state.chats.iter().any(|row| row.id == fresh));
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
        archive_menu_action(&mut state, &fresh, "Archive chat");
        assert_eq!(state.archived_count, 3);
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
    }

    #[test]
    fn demo_created_group_and_local_deleted_fixture_keep_the_roster_witness_current() {
        use crate::state::groups::GroupAction;
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_demo_group_roster",
            ThemeMode::Light,
            false,
        );
        assert!(state.backend.is_none());
        set_two_demo_archives_unread(&mut state);
        for action in [
            GroupAction::StartNewGroup,
            GroupAction::TogglePick(
                ChatId::from(crate::state::demo_seed::CHAT_MAYA),
                Arc::from("Maya Lin"),
            ),
            GroupAction::Next,
            GroupAction::SubjectChanged(String::from("Synthetic roster group")),
            GroupAction::Create,
        ] {
            let _ = state.update(Message::Groups(action));
        }
        let group = state
            .active_chat()
            .expect("synthetic created group")
            .clone();
        assert!(group.is_group);
        assert_eq!(group.title.as_ref(), "Synthetic roster group");
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
        archive_menu_action(&mut state, &group.id, "Archive chat");
        assert_eq!(state.archived_count, 3);
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));

        // Exercise existing local demo deletion only; it never sends to
        // a connected account. The witness must follow actual removal.
        assert!(state.backend.is_none());
        let _ = state.update(Message::DeleteChat(group.id.clone()));
        assert!(state.chats.iter().all(|row| row.id != group.id));
        assert_eq!(state.archived_count, 2);
        assert_eq!(observed_archive_banner(&state), Some(Some(2)));
    }

    #[test]
    fn incoming_demo_message_read_state_cannot_reuse_archive_authority() {
        let mut state = crate::views::test_support::demo_state_with(
            "archive_banner_untrusted_message",
            ThemeMode::Dark,
            true,
        );
        set_two_demo_archives_unread(&mut state);
        let id = ChatId::from(crate::state::demo_seed::CHAT_OLD_APT);
        let row = state.chats.iter().find(|row| row.id == id).unwrap();
        let timestamp = row.last_message_ts.saturating_add(1);
        let mut message = state.messages.iter().find(|m| !m.from_me).unwrap().clone();
        message.chat_id = id.clone();
        message.id = Arc::from("archive-upstream-synthetic-message");
        message.timestamp = timestamp;
        let _ = state.update(Message::BackendEvent(Box::new(
            crate::model::BackendEvent::MessageUpserted(Box::new(message)),
        )));
        assert_eq!(
            state
                .chats
                .iter()
                .find(|row| row.id == id)
                .unwrap()
                .unread_count,
            4
        );
        assert_eq!(observed_archive_banner(&state), None);
    }
}
