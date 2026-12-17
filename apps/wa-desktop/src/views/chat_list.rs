use super::avatar::{AvatarSubject, avatar};
use super::connection_banner::connection_banner;
use super::ellipsis::ellipsis;
use super::menus;
use super::popover::{Anchor, popover};
use super::rich_text as formatting;
use super::{FONT_BOLD, FONT_MEDIUM, format_chat_timestamp, header_button};
use crate::backend::api::ChatList;
use crate::model::{
    ChatFilter, ChatSummary, Confirmation, MediaBadge, MessageContent, NavTab, Popup,
    PresenceState, ReceiptStatus, ThemeMode, UiMessage, Withheld,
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

pub(crate) const BENCHMARK_SEARCH_RESULTS_ID: &str = "benchmark-search-results";
pub(crate) const BENCHMARK_SEARCH_FIRST_ID: &str = "benchmark-search-first";
pub(crate) const BENCHMARK_SEARCH_LAST_ID: &str = "benchmark-search-last";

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

    if !is_archived_view && state.archived_count > 0 && state.search_query.trim().is_empty() {
        top_items.push(archived_banner_row(mode, state.archived_count));
    }

    if let Some((total, messages)) = state.benchmark_sidebar_matches() {
        top_items.push(benchmark_search_results(state, total, messages));
        return container(column(top_items).width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::surface_panel(mode))
            .into();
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

/// Offline-only result widgets. The live sidebar still uses its normal
/// chat filter, and this view never reads or navigates the live message store.
fn benchmark_search_results<'a>(
    state: &'a AppState,
    total: usize,
    messages: Vec<&'a UiMessage>,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let mut rows = column![
        text(format!("{total} matching messages"))
            .size(typography::CHAT_TITLE)
            .color(p.text_primary)
    ];
    let last_index = messages.len().saturating_sub(1);
    for (index, message) in messages.into_iter().enumerate() {
        let body = match &message.content {
            MessageContent::Text(body) | MessageContent::Link { text: body, .. } => body,
            MessageContent::Media {
                caption: Some(body),
                ..
            } => body,
            _ => continue,
        };
        let title = state
            .chats
            .iter()
            .find(|chat| chat.id == message.chat_id)
            .map_or(message.chat_id.as_str(), |chat| chat.title.as_ref());
        let row = container(column![
            ellipsis(title, typography::CHAT_TITLE, p.text_primary),
            ellipsis(body, typography::CHAT_PREVIEW, p.text_secondary),
        ])
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::XS]));
        let row = if index == 0 {
            row.id(BENCHMARK_SEARCH_FIRST_ID)
        } else if index == last_index {
            row.id(BENCHMARK_SEARCH_LAST_ID)
        } else {
            row
        };
        rows = rows.push(row);
    }
    scrollable(
        rows.spacing(spacing::XS)
            .padding(Padding::from([spacing::XS, layout::CHAT_LIST_INSET]))
            .width(Length::Fill),
    )
    .id(BENCHMARK_SEARCH_RESULTS_ID)
    .height(Length::Fill)
    .direction(styles::thin_scrollbar())
    .style(styles::scrollbar(mode))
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

fn archived_banner_row<'a>(mode: ThemeMode, count: u32) -> Element<'a, Message> {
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
                text(count.to_string())
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary),
            ]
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
}
