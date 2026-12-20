use super::avatar::{AvatarSubject, avatar};
use super::{header_button, media_panel};
use crate::backend::store::phone_display_from_jid;
use crate::model::{
    ChatDetails, ChatId, ChatSummary, Confirmation, GroupParticipantInfo, MediaKind,
    MediaThumbItem, MessageContent, NavTab, RightDrawerMode, ThemeMode, UiMessage,
};
use crate::state::chat_search::SearchStatus;
use crate::state::chats::ChatsAction;
use crate::state::{AppState, Message, SEARCH_IN_CHAT_ID};
use crate::theme::{self, Icon, icon, layout, palette, radius, spacing, styles, typography};
use crate::timefmt;
use iced::border;
use iced::font::{self, Font};
use iced::widget::{
    button, column, container, image, rich_text, row, scrollable, space, span, text, text_input,
    toggler,
};
use iced::{Alignment, Background, Color, ContentFit, Element, Length, Padding};
use std::path::Path;

const fn medium_font() -> Font {
    Font {
        weight: font::Weight::Medium,
        ..theme::UI_FONT
    }
}

const fn bold_font() -> Font {
    Font {
        weight: font::Weight::Bold,
        ..theme::UI_FONT
    }
}

pub fn view(state: &AppState) -> Element<'_, Message> {
    if state.right_drawer == RightDrawerMode::Closed {
        return space()
            .width(Length::Fixed(0.0))
            .height(Length::Fixed(0.0))
            .into();
    }

    let mode = state.theme_mode;
    let body: Element<'_, Message> = match state.right_drawer {
        RightDrawerMode::Closed => unreachable!(),
        RightDrawerMode::SearchInChat => search_messages_view(state),
        RightDrawerMode::ChatInfo => chat_info_view(state),
        RightDrawerMode::Media => media_panel::drawer(state),
        RightDrawerMode::Disappearing => super::disappearing_drawer::view(state),
        RightDrawerMode::Encryption => super::encryption_drawer::view(state),
        RightDrawerMode::GroupInvite => super::group_info::invite_drawer(state),
        RightDrawerMode::GroupPermissions => super::group_permissions::drawer(state),
    };

    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(styles::surface_panel(mode))
        .into()
}

#[derive(Clone, Copy)]
enum DrawerHeaderKind {
    Search,
    Contact,
    Group,
}

fn drawer_header<'a>(
    mode: ThemeMode,
    title: &'a str,
    kind: DrawerHeaderKind,
) -> Element<'a, Message> {
    let p = palette(mode);
    let (inset, gap, font_size, font, close_tint) = match (mode, kind) {
        (ThemeMode::Light, DrawerHeaderKind::Search) => {
            (10.0, 0.0, 15.0, theme::UI_FONT, p.text_primary)
        }
        // Match the inner text inset of the light web contact header: 10 px
        // outer padding, the 40 px close target, then 8 px to the title.
        (ThemeMode::Light, DrawerHeaderKind::Contact) => {
            (10.0, 8.0, 16.0, theme::UI_FONT, p.text_secondary)
        }
        _ => (
            spacing::MD,
            spacing::MD,
            typography::CONV_HEADER_TITLE,
            medium_font(),
            p.text_secondary,
        ),
    };
    let close_btn = header_button(Icon::Close, close_tint)
        .style(styles::icon_button(mode))
        .on_press(Message::ToggleRightDrawer(RightDrawerMode::Closed));

    let header_row = row![
        close_btn,
        text(title).size(font_size).font(font).color(p.text_primary),
    ]
    .spacing(gap)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .height(Length::Fill);

    column![
        container(header_row)
            .width(Length::Fill)
            .height(Length::Fixed(layout::HEADER_HEIGHT))
            .padding(Padding::from([0.0, inset]))
            .style(styles::surface_header(mode)),
        horizontal_divider(mode),
    ]
    .width(Length::Fill)
    .into()
}

fn horizontal_divider(mode: ThemeMode) -> Element<'static, Message> {
    container(space().width(Length::Fill).height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(styles::divider(mode))
        .into()
}

fn section_gap(mode: ThemeMode) -> Element<'static, Message> {
    container(space().width(Length::Fill).height(Length::Fixed(8.0)))
        .width(Length::Fill)
        .height(Length::Fixed(8.0))
        .style(styles::info_drawer_gap(mode))
        .into()
}

fn search_messages_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let query = state.search_in_chat_query.trim();

    let mut search_bar = row![
        icon(Icon::Search, 16.0, p.text_secondary),
        text_input("Search...", &state.search_in_chat_query)
            .id(SEARCH_IN_CHAT_ID)
            .size(typography::CHAT_PREVIEW)
            .padding(Padding::from([6.0, 4.0]))
            .width(Length::Fill)
            .style(styles::search_input_borderless(mode))
            .on_input(Message::SearchInChatChanged)
            .on_submit(Message::SubmitSearchInChat),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if !state.search_in_chat_query.is_empty() {
        let clear_btn = button(
            container(icon(Icon::Close, 14.0, p.text_secondary))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(24.0))
        .height(Length::Fixed(24.0))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(Message::SearchInChatChanged(String::new()));
        search_bar = search_bar.push(clear_btn);
    }

    let search_pill = container(search_bar)
        .width(Length::Fill)
        .height(Length::Fixed(layout::SEARCH_BAR_HEIGHT))
        .padding(Padding::from([0.0, spacing::MD]))
        .center_y(Length::Fixed(layout::SEARCH_BAR_HEIGHT))
        .style(styles::search_pill_box(mode));

    let results_area: Element<'_, Message> = if query.is_empty() {
        container(
            column![
                icon(Icon::Search, 28.0, p.text_muted),
                text("Search for messages in this chat")
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_secondary)
                    .align_x(Alignment::Center),
            ]
            .spacing(spacing::SM)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .padding(Padding::from([spacing::HUGE, spacing::XL]))
        .into()
    } else {
        match state.search_in_chat_status() {
            SearchStatus::Idle => search_notice(mode, "Press Enter to search", false),
            SearchStatus::Pending => search_notice(mode, "Searching messages…", false),
            SearchStatus::Failed => search_notice(mode, "Couldn't search messages", true),
            SearchStatus::Complete(matches) if matches.is_empty() => {
                search_notice(mode, "No messages found", false)
            }
            SearchStatus::Complete(matches) => {
                let now_secs = wacore::time::now_secs();
                let count_label = if matches.len() == 1 {
                    "1 matching message".to_string()
                } else {
                    format!("{} matching messages", matches.len())
                };

                let mut list = column![
                    container(
                        text(count_label)
                            .size(typography::CHAT_TIME)
                            .color(p.text_muted),
                    )
                    .padding(Padding::from([spacing::XS, spacing::LG]).bottom(spacing::SM)),
                ]
                .width(Length::Fill);

                for msg in matches {
                    list = list.push(search_result_row(mode, msg, query, now_secs));
                    list = list.push(
                        container(horizontal_divider(mode))
                            .padding(Padding::from([0.0, spacing::LG])),
                    );
                }

                scrollable(list)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .direction(styles::thin_scrollbar())
                    .style(styles::scrollbar(mode))
                    .into()
            }
        }
    };

    column![
        drawer_header(mode, "Search messages", DrawerHeaderKind::Search),
        container(search_pill)
            .width(Length::Fill)
            .padding(Padding::from([spacing::MD, spacing::LG])),
        horizontal_divider(mode),
        results_area,
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn search_notice(mode: ThemeMode, label: &'static str, retry: bool) -> Element<'static, Message> {
    let p = palette(mode);
    let mut content = column![
        text(label)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary),
    ]
    .spacing(spacing::SM)
    .align_x(Alignment::Center);
    if retry {
        content = content.push(
            button(text("Retry"))
                .style(styles::drawer_row_button(mode))
                .on_press(Message::SubmitSearchInChat),
        );
    }
    container(content)
        .width(Length::Fill)
        .center_x(Length::Fill)
        .padding(Padding::from([spacing::XXXL, spacing::LG]))
        .into()
}

fn searchable_text(content: &MessageContent) -> Option<&str> {
    match content {
        MessageContent::Text(body) | MessageContent::Link { text: body, .. } => Some(body.as_str()),
        MessageContent::Media {
            attachment,
            caption,
        } => caption
            .as_deref()
            .filter(|c| !c.is_empty())
            .or(attachment.file_name.as_deref()),
        MessageContent::Poll { question, .. } => Some(question.as_str()),
        MessageContent::System(s) => Some(s.as_str()),
        MessageContent::Revoked
        | MessageContent::Unsupported(_)
        | MessageContent::ReceivedEvent(_)
        | MessageContent::Withheld(_) => None,
    }
}

fn search_result_row<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    query: &str,
    now_secs: i64,
) -> Element<'a, Message> {
    let p = palette(mode);
    let sender_label: &str = if msg.from_me {
        "You"
    } else {
        msg.sender_name.as_ref()
    };
    let time_label = timefmt::compact_label(
        timefmt::wall_clock(msg.timestamp),
        timefmt::wall_clock(now_secs),
    );
    let body = searchable_text(&msg.content).unwrap_or("");
    let snippet = extract_match_snippet(body, query, 110);
    let highlighted = build_highlighted_snippet(&snippet, query, p.text_primary, p.accent);

    let top_row = row![
        text(sender_label)
            .size(typography::CONV_SUBTITLE)
            .font(medium_font())
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .width(Length::Fill),
        text(time_label)
            .size(typography::CHAT_TIME)
            .color(p.text_muted),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center);

    let card = column![top_row, highlighted]
        .spacing(spacing::XS)
        .width(Length::Fill);

    button(card)
        .width(Length::Fill)
        .padding(Padding::from([10.0, spacing::LG]))
        .style(styles::drawer_row_button(mode))
        .on_press(Message::SelectChat(msg.chat_id.clone()))
        .into()
}

fn build_highlighted_snippet<'a>(
    snippet: &str,
    query: &str,
    base_color: Color,
    highlight_color: Color,
) -> Element<'a, Message> {
    let segments = split_case_insensitive(snippet, query);
    let spans: Vec<text::Span<'a, iced::Never, Font>> = segments
        .into_iter()
        .map(|(part, is_match)| {
            if is_match {
                span(part).color(highlight_color).font(bold_font())
            } else {
                span(part).color(base_color)
            }
        })
        .collect();

    rich_text(spans)
        .on_link_click(iced::never)
        .size(typography::CHAT_PREVIEW)
        .line_height(typography::LINE_HEIGHT_BODY)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

fn chat_info_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    let Some(chat) = state.active_chat() else {
        return column![
            drawer_header(mode, "Contact info", DrawerHeaderKind::Contact),
            container(
                text("Select a chat to view details")
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_secondary),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    };

    let details = state
        .active_details
        .as_ref()
        .filter(|d| d.chat_id == chat.id);

    let is_group = details.map_or(chat.is_group, |d| d.is_group);
    let (header_title, header_kind) = if is_group {
        ("Group info", DrawerHeaderKind::Group)
    } else {
        ("Contact info", DrawerHeaderKind::Contact)
    };

    let group_details = details.filter(|d| d.is_group);
    let mut sections = column![
        profile_hero_section(
            mode,
            chat,
            details,
            is_group,
            group_details.and_then(|d| super::group_info::subject_title(state, d)),
        ),
        section_gap(mode),
        match group_details {
            Some(d) => super::group_info::description_section(state, d),
            None => about_section(mode, details, is_group),
        },
        section_gap(mode),
        media_preview_section(state, mode, details),
        section_gap(mode),
        quick_settings_section(mode, chat, details),
    ]
    .width(Length::Fill);

    if is_group {
        if let Some(permissions) =
            group_details.and_then(|d| super::group_permissions::entry_row(state, d))
        {
            sections = sections.push(section_gap(mode));
            sections = sections.push(permissions);
        }
        sections = sections.push(section_gap(mode));
        sections = sections.push(participants_section(state, mode, details));
    }

    sections = sections.push(section_gap(mode));
    let confirmed_block = if state.is_demo_mode() {
        details.map(|d| d.is_blocked)
    } else {
        state.observed_current_block(&chat.id)
    };
    sections = sections.push(danger_actions_section(
        mode,
        chat,
        details,
        is_group,
        confirmed_block,
    ));

    let scroll = scrollable(sections)
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode));

    column![drawer_header(mode, header_title, header_kind), scroll]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn profile_hero_section<'a>(
    mode: ThemeMode,
    chat: &'a ChatSummary,
    details: Option<&'a ChatDetails>,
    is_group: bool,
    title_override: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let title = details.map_or(chat.title.as_ref(), |d| d.title.as_ref());
    let subtitle = if is_group {
        if let Some(d) = details
            && !d.participants.is_empty()
        {
            let count = d.participants.len();
            if count == 1 {
                "Group · 1 participant".to_string()
            } else {
                format!("Group · {count} participants")
            }
        } else if let Some(d) = details
            && !d.subtitle.is_empty()
        {
            d.subtitle.clone()
        } else {
            "Group".to_string()
        }
    } else {
        let phone = details
            .map(|d| d.subtitle.clone())
            .filter(|subtitle| !subtitle.is_empty())
            .or_else(|| phone_display_from_jid(chat.id.as_str()))
            .unwrap_or_default();
        peer_line(chat, title, &phone).unwrap_or_default()
    };

    let hero_avatar = avatar(
        mode,
        AvatarSubject::of_summary(chat),
        chat.avatar_path.as_deref(),
        layout::AVATAR_HERO,
    );

    let title_line = title_override.unwrap_or_else(|| {
        text(title)
            .size(typography::HERO_NAME)
            .font(medium_font())
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .align_x(Alignment::Center)
            .into()
    });
    let hero = column![
        hero_avatar,
        title_line,
        text(subtitle)
            .size(typography::INFO_META)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .align_x(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .align_x(Alignment::Center)
    .width(Length::Fill);

    container(hero)
        .width(Length::Fill)
        .padding(Padding::from([spacing::XXL, spacing::XL]))
        .style(styles::info_drawer_section(mode))
        .into()
}

fn about_section<'a>(
    mode: ThemeMode,
    details: Option<&'a ChatDetails>,
    is_group: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let heading = if is_group { "Description" } else { "About" };
    let body = details
        .and_then(|d| d.about_or_description.as_deref())
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(if is_group {
            "No group description"
        } else {
            "Hey there! I am using WhatsApp."
        });

    let col = column![
        text(heading)
            .size(typography::CONV_SUBTITLE)
            .color(p.text_secondary),
        text(body)
            .size(typography::MESSAGE_BODY)
            .line_height(typography::LINE_HEIGHT_BODY)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(spacing::XS)
    .width(Length::Fill);

    container(col)
        .width(Length::Fill)
        .padding(Padding::from([14.0, spacing::XL]))
        .style(styles::info_drawer_section(mode))
        .into()
}

fn media_preview_section<'a>(
    state: &'a AppState,
    mode: ThemeMode,
    details: Option<&'a ChatDetails>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let derived_thumbs = derive_media_thumbs_from_messages(&state.messages);
    let (thumbs, total_count): (Vec<MediaThumbItem>, u32) = match details {
        Some(d) if !d.shared_media_thumbs.is_empty() || d.shared_media_count > 0 => (
            d.shared_media_thumbs.iter().take(3).cloned().collect(),
            d.shared_media_count.max(d.shared_media_thumbs.len() as u32),
        ),
        _ => {
            let count = derived_thumbs.len() as u32;
            (derived_thumbs.into_iter().take(3).collect(), count)
        }
    };

    let header = button(
        row![
            text("Media, links and docs")
                .size(typography::INFO_META)
                .color(p.text_secondary)
                .width(Length::Fill),
            text(total_count.to_string())
                .size(typography::CONV_SUBTITLE)
                .color(p.text_secondary),
            icon(Icon::ChevronRight, 14.0, p.text_secondary),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(0)
    .style(styles::drawer_row_button(mode))
    .on_press(Message::Chats(ChatsAction::OpenDrawerMedia));

    let mut content = column![header].spacing(spacing::MD).width(Length::Fill);

    if thumbs.is_empty() {
        content = content.push(
            text("No media shared yet")
                .size(typography::CONV_SUBTITLE)
                .color(p.text_muted),
        );
    } else {
        let mut tiles = row![].spacing(spacing::SM).width(Length::Fill);
        for (idx, item) in thumbs.into_iter().enumerate() {
            tiles = tiles.push(media_thumb_tile(mode, item, idx));
        }
        content = content.push(tiles);
    }

    container(content)
        .width(Length::Fill)
        .padding(Padding::from([14.0, spacing::XL]))
        .style(styles::info_drawer_section(mode))
        .into()
}

fn media_thumb_tile(
    mode: ThemeMode,
    item: MediaThumbItem,
    slot_idx: usize,
) -> Element<'static, Message> {
    if let Some(path) = item.thumb_path.as_deref()
        && path.is_file()
    {
        let img = image(image::Handle::from_path(path))
            .width(Length::Fixed(94.0))
            .height(Length::Fixed(74.0))
            .content_fit(ContentFit::Cover)
            .border_radius(radius::BUBBLE);

        return button(img)
            .padding(0)
            .style(styles::menu_item_button(mode))
            .on_press(Message::OpenLightbox(path.to_path_buf()))
            .into();
    }

    let (bg, fg) = theme::avatar_colors(mode, slot_idx * 2 + 1);
    let kind_icon = match item.kind {
        MediaKind::Image | MediaKind::Sticker => Icon::Image,
        MediaKind::Video => Icon::Video,
        MediaKind::Audio => Icon::Audio,
        MediaKind::VoiceNote => Icon::Mic,
        MediaKind::Document => Icon::Document,
    };

    let tile_body = column![
        icon(kind_icon, 20.0, fg),
        text(truncate_label(&item.label, 12))
            .size(11.0)
            .color(fg)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(spacing::XS)
    .align_x(Alignment::Center);

    container(tile_body)
        .width(Length::Fixed(94.0))
        .height(Length::Fixed(74.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(spacing::XS)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(bg)),
            border: border::rounded(radius::BUBBLE),
            ..Default::default()
        })
        .into()
}

fn derive_media_thumbs_from_messages(messages: &[UiMessage]) -> Vec<MediaThumbItem> {
    messages
        .iter()
        .rev()
        .filter_map(|msg| {
            let MessageContent::Media {
                attachment,
                caption,
            } = &msg.content
            else {
                return None;
            };
            let label = attachment
                .file_name
                .clone()
                .or_else(|| caption.clone())
                .unwrap_or_else(|| attachment.kind.label().to_string());
            Some(MediaThumbItem {
                message_id: msg.id.clone(),
                thumb_path: attachment
                    .thumb_path
                    .clone()
                    .or_else(|| attachment.local_path.clone()),
                kind: attachment.kind,
                label,
            })
        })
        .collect()
}

fn quick_settings_section<'a>(
    mode: ThemeMode,
    chat: &'a ChatSummary,
    details: Option<&'a ChatDetails>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let is_muted = chat.is_muted_at(wacore::time::now_secs());
    let starred_count = details.map_or(0, |d| d.starred_count);
    let disappearing_status = format_ephemeral_timer(details.and_then(|d| d.ephemeral_secs));

    let light_contact = mode == ThemeMode::Light && !details.map_or(chat.is_group, |d| d.is_group);
    let title = text("Starred messages")
        .size(if light_contact {
            16.0
        } else {
            typography::MESSAGE_BODY
        })
        .color(p.text_primary)
        .width(Length::Fill);
    let count = text(starred_count.to_string())
        .size(typography::CONV_SUBTITLE)
        .color(p.text_secondary);
    let chevron = icon(Icon::ChevronRight, 14.0, p.text_secondary);
    let starred_row = if light_contact {
        let mut content = row![
            icon(Icon::Star, 24.0, Color::from_rgba(0.0, 0.0, 0.0, 0.6)),
            title,
        ]
        .spacing(22.0)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        if starred_count > 0 {
            content = content.push(count).push(chevron);
        }
        button(content)
            .width(Length::Fill)
            .height(58.0)
            .padding(Padding {
                top: 13.0,
                right: spacing::MD,
                bottom: 21.0,
                left: 38.0,
            })
    } else {
        button(
            row![
                icon(Icon::Star, 18.0, p.text_secondary),
                title,
                count,
                chevron,
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([10.0, spacing::SM]))
    }
    .style(styles::drawer_row_button(mode))
    .on_press(Message::SelectNavTab(NavTab::Starred));

    let mute_chat_id = chat.id.clone();
    let mute_row = container(
        row![
            icon(Icon::Mute, 18.0, p.text_secondary),
            text("Mute notifications")
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary)
                .width(Length::Fill),
            toggler(is_muted)
                .size(20.0)
                .style(styles::toggler(mode))
                .on_toggle(move |_| Message::ToggleMuteChat(mute_chat_id.clone())),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, spacing::SM]));

    let disappearing_row = button(
        row![
            icon(Icon::Clock, 18.0, p.text_secondary),
            text("Disappearing messages")
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary)
                .width(Length::Fill),
            text(disappearing_status)
                .size(typography::CONV_SUBTITLE)
                .color(p.text_secondary),
            icon(Icon::ChevronRight, 14.0, p.text_secondary),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, spacing::SM]))
    .style(styles::drawer_row_button(mode))
    .on_press(Message::ToggleRightDrawer(RightDrawerMode::Disappearing));

    let encryption_row = button(
        row![
            icon(Icon::Lock, 18.0, p.text_secondary),
            column![
                text("Encryption")
                    .size(typography::MESSAGE_BODY)
                    .color(p.text_primary),
                text(if chat.is_group {
                    "Messages are end-to-end encrypted."
                } else {
                    "Messages are end-to-end encrypted. Click to verify."
                })
                .size(typography::CONV_SUBTITLE)
                .color(p.text_secondary),
            ]
            .spacing(spacing::XXS)
            .width(Length::Fill),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, spacing::SM]))
    .style(styles::drawer_row_button(mode))
    .on_press_maybe(
        (!chat.is_group).then_some(Message::ToggleRightDrawer(RightDrawerMode::Encryption)),
    );

    let favourite_row = button(
        row![
            icon(Icon::Heart, 18.0, p.text_secondary),
            text(if chat.is_favorite {
                "Remove from favourites"
            } else {
                "Add to favourites"
            })
            .size(typography::MESSAGE_BODY)
            .color(p.text_primary)
            .width(Length::Fill),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([10.0, spacing::SM]))
    .style(styles::drawer_row_button(mode))
    .on_press(Message::ToggleFavoriteChat(chat.id.clone()));

    let (rows, outer_inset) = if light_contact {
        // Only the light contact Starred row spans the full section.
        let siblings = column![mute_row, disappearing_row, encryption_row, favourite_row]
            .spacing(spacing::XXS)
            .width(Length::Fill);
        (
            column![
                starred_row,
                container(siblings).padding(Padding::from([0.0, spacing::MD])),
            ],
            0.0,
        )
    } else {
        (
            column![
                starred_row,
                mute_row,
                disappearing_row,
                encryption_row,
                favourite_row,
            ],
            spacing::MD,
        )
    };
    let rows = rows.spacing(spacing::XXS).width(Length::Fill);

    container(rows)
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, outer_inset]))
        .style(styles::info_drawer_section(mode))
        .into()
}

fn participants_section<'a>(
    state: &'a AppState,
    mode: ThemeMode,
    details: Option<&'a ChatDetails>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let participants: &[GroupParticipantInfo] = details.map_or(&[], |d| d.participants.as_slice());
    let count_heading = if participants.len() == 1 {
        "1 participant".to_string()
    } else {
        format!("{} participants", participants.len())
    };

    let mut col = column![
        container(
            text(count_heading)
                .size(typography::INFO_META)
                .color(p.text_secondary),
        )
        .padding(Padding::from([0.0, spacing::XS]).bottom(spacing::XS)),
    ]
    .spacing(spacing::XS)
    .width(Length::Fill);
    if let Some(details) = details {
        col = col.push(super::group_admin::member_actions(state, details));
    }

    if participants.is_empty() {
        col = col.push(
            container(
                text("Participant list unavailable")
                    .size(typography::CONV_SUBTITLE)
                    .color(p.text_muted),
            )
            .padding(Padding::from([spacing::XS, spacing::XS])),
        );
    } else {
        for member in participants {
            let row = participant_row(mode, member, state.photo_of(&member.jid));
            col = col.push(match details {
                Some(details) => super::group_admin::member_row(state, details, member, row),
                None => row,
            });
        }
    }

    container(col)
        .width(Length::Fill)
        .padding(Padding::from([14.0, spacing::LG]))
        .style(styles::info_drawer_section(mode))
        .into()
}

fn participant_row<'a>(
    mode: ThemeMode,
    member: &'a GroupParticipantInfo,
    photo: Option<&'a Path>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let member_avatar = avatar(mode, AvatarSubject::Person, photo, 36.0);

    let mut info_col = column![
        text(member.display_name.as_ref())
            .size(typography::MESSAGE_BODY)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(1.0)
    .width(Length::Fill);

    if let Some(phone) = &member.phone_display
        && !phone.is_empty()
    {
        info_col = info_col.push(
            text(phone.as_str())
                .size(typography::CHAT_TIME)
                .color(p.text_secondary)
                .wrapping(text::Wrapping::None),
        );
    }

    let mut row_items = row![member_avatar, info_col]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    if member.is_admin || member.is_super_admin {
        let badge = container(
            text("Group admin")
                .size(11.0)
                .font(medium_font())
                .color(p.filter_active_fg),
        )
        .padding(Padding::from([2.0, 7.0]))
        .style(styles::admin_badge(mode));
        row_items = row_items.push(badge);
    }

    container(row_items)
        .width(Length::Fill)
        .padding(Padding::from([6.0, spacing::XS]))
        .into()
}

fn danger_actions_section<'a>(
    mode: ThemeMode,
    chat: &'a ChatSummary,
    details: Option<&'a ChatDetails>,
    is_group: bool,
    confirmed_block: Option<bool>,
) -> Element<'a, Message> {
    let chat_id: ChatId = chat.id.clone();
    let title = details.map_or(chat.title.as_ref(), |d| d.title.as_ref());

    let mut actions = column![].spacing(spacing::XXS).width(Length::Fill);

    if !is_group && confirmed_block.is_none() {
        actions = actions.push(
            button(text("Check block status").size(typography::MENU_ITEM))
                .style(styles::text_link_button(mode))
                .on_press(Message::Account(
                    crate::state::account::AccountAction::CheckBlockStatus(chat_id.clone()),
                )),
        );
    }
    if let Some(is_blocked) = confirmed_block.filter(|_| !is_group) {
        let block_label = if is_blocked {
            format!("Unblock {title}")
        } else {
            format!("Block {title}")
        };
        actions = actions.push(danger_action_row(
            mode,
            Icon::Block,
            block_label,
            if is_blocked {
                Message::ToggleBlockChat(chat_id.clone())
            } else {
                Message::RequestConfirm(Confirmation::BlockChat(chat_id.clone()))
            },
        ));
    }

    actions = actions.push(danger_action_row(
        mode,
        Icon::Trash,
        "Clear chat".to_string(),
        Message::RequestConfirm(Confirmation::ClearChat(chat_id.clone())),
    ));

    if is_group {
        actions = actions.push(danger_action_row(
            mode,
            Icon::Logout,
            "Exit group".to_string(),
            Message::RequestConfirm(Confirmation::LeaveGroup(chat_id)),
        ));
    } else {
        actions = actions.push(danger_action_row(
            mode,
            Icon::Trash,
            "Delete chat".to_string(),
            Message::RequestConfirm(Confirmation::DeleteChat(chat_id)),
        ));
    }

    container(actions)
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::MD]).bottom(spacing::XXL))
        .style(styles::info_drawer_section(mode))
        .into()
}

fn danger_action_row(
    mode: ThemeMode,
    kind: Icon,
    label: String,
    on_press: Message,
) -> Element<'static, Message> {
    let p = palette(mode);
    button(
        row![
            icon(kind, 18.0, p.danger),
            text(label)
                .size(typography::MESSAGE_BODY)
                .color(p.danger)
                .shaping(text::Shaping::Advanced),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([11.0, spacing::SM]))
    .style(styles::danger_row_button(mode))
    .on_press(on_press)
    .into()
}

/// What goes under a contact's title: the `~Name` of an unsaved number, or
/// else the number when the title is not already it.
pub(super) fn peer_line(chat: &ChatSummary, title: &str, phone: &str) -> Option<String> {
    if let Some(name) = chat.identity.tilde_name() {
        return Some(format!("~ {name}"));
    }
    (!phone.is_empty() && phone != title).then(|| phone.to_string())
}

fn format_ephemeral_timer(secs: Option<u32>) -> String {
    match secs {
        None | Some(0) => "Off".to_string(),
        Some(86_400) => "24 hours".to_string(),
        Some(604_800) => "7 days".to_string(),
        Some(7_776_000) => "90 days".to_string(),
        Some(s) if s >= 86_400 => format!("{} days", s / 86_400),
        Some(s) if s >= 3600 => format!("{} hours", s / 3600),
        Some(s) => format!("{s} sec"),
    }
}

fn truncate_label(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

fn extract_match_snippet(text: &str, query: &str, max_chars: usize) -> String {
    let single_line = text.replace(['\n', '\r'], " ");
    let total_chars = single_line.chars().count();
    if total_chars <= max_chars {
        return single_line;
    }

    let lower_text = single_line.to_lowercase();
    let lower_query = query.to_lowercase();
    let match_char_idx = lower_text
        .find(&lower_query)
        .map(|byte_idx| lower_text[..byte_idx].chars().count())
        .unwrap_or(0);

    let start = match_char_idx.saturating_sub(max_chars / 3);
    let end = (start + max_chars).min(total_chars);
    let slice: String = single_line.chars().skip(start).take(end - start).collect();

    match (start > 0, end < total_chars) {
        (true, true) => format!("...{slice}..."),
        (true, false) => format!("...{slice}"),
        (false, true) => format!("{slice}..."),
        (false, false) => slice,
    }
}

fn split_case_insensitive(text: &str, query: &str) -> Vec<(String, bool)> {
    if query.is_empty() {
        return vec![(text.to_string(), false)];
    }

    let text_chars: Vec<char> = text.chars().collect();
    let needle_chars: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle_chars.is_empty() || needle_chars.len() > text_chars.len() {
        return vec![(text.to_string(), false)];
    }

    let lower_chars: Vec<char> = text_chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();

    let mut out = Vec::new();
    let mut cursor = 0usize;
    let mut i = 0usize;
    let needle_len = needle_chars.len();

    while i + needle_len <= lower_chars.len() {
        if lower_chars[i..i + needle_len] == needle_chars[..] {
            if i > cursor {
                out.push((text_chars[cursor..i].iter().collect(), false));
            }
            out.push((text_chars[i..i + needle_len].iter().collect(), true));
            i += needle_len;
            cursor = i;
        } else {
            i += 1;
        }
    }

    if cursor < text_chars.len() {
        out.push((text_chars[cursor..].iter().collect(), false));
    }

    if out.is_empty() {
        vec![(text.to_string(), false)]
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppConfig, DemoMode, PresenceState, ReceiptStatus};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn sample_group_state() -> AppState {
        let (mut state, _) = AppState::boot(AppConfig {
            data_dir: PathBuf::from("/tmp/wa-test-data"),
            cache_dir: PathBuf::from("/tmp/wa-test-cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        });
        let chat_id = ChatId::new("120363012345678901@g.us");
        state.chats.push(ChatSummary {
            id: chat_id.clone(),
            title: Arc::from("Rust Core Team"),
            is_group: true,
            is_archived: false,
            is_pinned: true,
            is_muted: true,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Shipped!".to_string(),
            last_message_ts: 1_770_000_000,
            last_message_from_me: true,
            last_message_receipt: Some(ReceiptStatus::Read),
            last_message_media_tag: None,
            presence: PresenceState::Unknown,
            avatar_path: None,
            avatar_id: None,
            identity: Default::default(),
        });
        state.active_chat_id = Some(chat_id.clone());
        state.active_details = Some(ChatDetails {
            chat_id: chat_id.clone(),
            title: Arc::from("Rust Core Team"),
            subtitle: "Group · 2 participants".to_string(),
            about_or_description: Some("Building fast, calm software.".to_string()),
            is_group: true,
            is_blocked: false,
            is_muted: true,
            is_archived: false,
            is_pinned: true,
            ephemeral_secs: Some(604_800),
            starred_count: 6,
            participants: vec![
                GroupParticipantInfo {
                    jid: Arc::from("15550148821@s.whatsapp.net"),
                    display_name: Arc::from("Elena Lin"),
                    phone_display: Some("+1 (555) 014-8821".to_string()),
                    is_admin: true,
                    is_super_admin: true,
                    avatar_color_idx: 0,
                },
                GroupParticipantInfo {
                    jid: Arc::from("15550192233@s.whatsapp.net"),
                    display_name: Arc::from("Sam Rivera"),
                    phone_display: Some("+1 (555) 019-2233".to_string()),
                    is_admin: false,
                    is_super_admin: false,
                    avatar_color_idx: 3,
                },
            ],
            shared_media_thumbs: vec![MediaThumbItem {
                message_id: Arc::from("m-doc"),
                thumb_path: None,
                kind: MediaKind::Document,
                label: "WDS_Tokens.pdf".to_string(),
            }],
            shared_media_count: 14,
            can_change_settings: true,
        });
        state.messages.push(UiMessage {
            id: Arc::from("m1"),
            chat_id,
            sender_jid: Arc::from("15550148821@s.whatsapp.net"),
            sender_name: Arc::from("Elena Lin"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_770_000_000,
            content: MessageContent::Text("Idle RSS is under 45 MiB on Wayland.".to_string()),
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        });
        state
    }

    #[test]
    fn light_drawer_headers_match_web_title_and_close_insets() {
        use DrawerHeaderKind::{Contact, Group, Search};

        for (mode, kind, title_x, close_x) in [
            (ThemeMode::Light, Search, 50.0, 11.0),
            (ThemeMode::Light, Contact, 58.0, 11.0),
            (ThemeMode::Light, Group, 64.0, 13.0),
            (ThemeMode::Dark, Search, 64.0, 13.0),
            (ThemeMode::Dark, Contact, 64.0, 13.0),
            (ThemeMode::Dark, Group, 64.0, 13.0),
        ] {
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (409.0, 65.0),
                drawer_header(mode, "Drawer title", kind),
            );
            let title = ui.find("Drawer title").expect("drawer title").bounds();
            assert_eq!(title.x, title_x);
            ui.point_at(iced::Point::new(close_x, 32.0));
            let _ = ui.simulate(iced_test::simulator::click());
            let messages = ui.into_messages().collect::<Vec<_>>();
            assert!(matches!(
                messages.as_slice(),
                [Message::ToggleRightDrawer(RightDrawerMode::Closed)]
            ));
        }
    }

    #[test]
    fn light_contact_starred_row_matches_web_and_opens_starred() {
        let state = sample_group_state();
        let chat = ChatSummary {
            is_group: false,
            ..state.chats[0].clone()
        };
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (399.0, 340.0),
            quick_settings_section(ThemeMode::Light, &chat, None),
        );
        let title = ui.find("Starred messages").expect("starred title").bounds();
        assert_eq!(title.x, 84.0);
        assert!(ui.find("0").is_err(), "hide the empty count");
        // Left edge near the bottom of the full-height row is clickable too.
        ui.point_at(iced::Point::new(2.0, spacing::SM + 57.0));
        let _ = ui.simulate(iced_test::simulator::click());
        assert!(matches!(
            ui.into_messages().collect::<Vec<_>>().as_slice(),
            [Message::SelectNavTab(NavTab::Starred)]
        ));
    }

    #[test]
    fn starred_count_is_retained_for_light_contacts_and_light_groups() {
        let state = sample_group_state();
        let contact = ChatSummary {
            is_group: false,
            ..state.chats[0].clone()
        };
        let details = ChatDetails {
            is_group: false,
            ..state.active_details.as_ref().unwrap().clone()
        };
        for (chat, details, count_label) in [
            (&contact, Some(&details), "6"),
            (&state.chats[0], None, "0"),
        ] {
            let mut ui = iced_test::Simulator::with_size(
                iced::Settings::default(),
                (399.0, 340.0),
                quick_settings_section(ThemeMode::Light, chat, details),
            );
            assert!(ui.find(count_label).is_ok(), "missing count {count_label}");
        }
    }

    #[test]
    fn case_insensitive_highlighter_splits_matches_precisely() {
        let parts = split_case_insensitive("Rust memory RSS target on rust", "rust");
        assert_eq!(
            parts,
            vec![
                ("Rust".to_string(), true),
                (" memory RSS target on ".to_string(), false),
                ("rust".to_string(), true),
            ]
        );
    }

    #[test]
    fn ephemeral_timer_and_jid_formatting_work() {
        assert_eq!(format_ephemeral_timer(None), "Off");
        assert_eq!(format_ephemeral_timer(Some(0)), "Off");
        assert_eq!(format_ephemeral_timer(Some(86_400)), "24 hours");
        assert_eq!(format_ephemeral_timer(Some(604_800)), "7 days");
        assert_eq!(format_ephemeral_timer(Some(7_776_000)), "90 days");
    }

    #[test]
    fn unsaved_contact_shows_the_profile_name_under_the_number() {
        let state = sample_group_state();
        let unsaved = ChatSummary {
            identity: crate::model::PeerIdentity::Unsaved {
                push_name: Some("Ally".into()),
            },
            ..state.chats[0].clone()
        };
        let saved = ChatSummary {
            identity: crate::model::PeerIdentity::Saved,
            ..state.chats[0].clone()
        };
        let number = "+1 555-010-0201";

        assert_eq!(
            peer_line(&unsaved, number, number).as_deref(),
            Some("~ Ally")
        );
        assert_eq!(peer_line(&saved, "Alice", number).as_deref(), Some(number));
        assert_eq!(peer_line(&saved, number, number), None);
    }

    #[test]
    fn demo_history_is_not_used_as_the_result_of_a_live_search() {
        use crate::model::{AppError, BackendCommand, BackendEvent, ChatSearchKey};
        use crate::state::chat_search::fixture_with_backend;
        use iced_test::Simulator;
        use std::sync::Arc;

        let (mut state, commands) = fixture_with_backend();
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
        let mut alfa = state.messages[0].clone();
        alfa.from_me = false;
        alfa.sender_name = Arc::from("Fixture author");
        alfa.content = MessageContent::Text("alfa only".into());
        let mut zebra = alfa.clone();
        zebra.content = MessageContent::Text("zebra only".into());
        state.messages.push(zebra.clone());

        let next_search = || {
            while let Ok(command) = commands.try_recv() {
                if let BackendCommand::SearchMessagesInChat { key, .. } = command {
                    return key;
                }
            }
            panic!("expected search command");
        };
        let respond = |state: &mut AppState,
                       key: ChatSearchKey,
                       outcome: Result<Vec<UiMessage>, AppError>| {
            let _ = state.update(Message::BackendEvent(Box::new(
                BackendEvent::SearchResults { key, outcome },
            )));
        };
        let has_label = |state: &AppState, label: &str| {
            let mut ui = Simulator::with_size(iced::Settings::default(), (450., 720.), view(state));
            ui.find(label).is_ok()
        };

        let _ = state.update(Message::SearchInChatChanged("alfa".into()));
        let _ = state.update(Message::SubmitSearchInChat);
        let old = next_search();
        respond(&mut state, old.clone(), Ok(vec![alfa]));
        assert!(has_label(&state, "1 matching message"));

        let _ = state.update(Message::SearchInChatChanged(" zebra ".into()));
        assert!(has_label(&state, "Press Enter to search"));
        assert!(!has_label(&state, "1 matching message"));
        let _ = state.update(Message::SubmitSearchInChat);
        let first = next_search();
        assert_eq!(first.query.as_ref(), "zebra");
        assert!(has_label(&state, "Searching messages…"));
        assert!(!has_label(&state, "1 matching message"));

        respond(
            &mut state,
            first.clone(),
            Err(AppError::Backend("fixture failed".into())),
        );
        assert!(has_label(&state, "Couldn't search messages"));
        assert!(!has_label(&state, "No messages found"));
        assert!(!has_label(&state, "1 matching message"));
        let messages = {
            let mut ui =
                Simulator::with_size(iced::Settings::default(), (450., 720.), view(&state));
            ui.click("Retry").expect("retry is actionable");
            ui.into_messages().collect::<Vec<_>>()
        };
        assert!(matches!(messages.as_slice(), [Message::SubmitSearchInChat]));
        for message in messages {
            let _ = state.update(message);
        }
        let retry = next_search();
        assert_ne!(first, retry);
        respond(&mut state, old, Ok(vec![zebra.clone()]));
        respond(
            &mut state,
            first,
            Err(AppError::Backend("late error".into())),
        );
        assert!(has_label(&state, "Searching messages…"));
        respond(&mut state, retry, Ok(vec![]));
        assert!(has_label(&state, "No messages found"));
        assert!(!has_label(&state, "1 matching message"));

        let _ = state.update(Message::SubmitSearchInChat);
        let success = next_search();
        respond(&mut state, success, Ok(vec![zebra]));
        assert!(has_label(&state, "1 matching message"));
        let mut ui = Simulator::with_size(iced::Settings::default(), (450., 720.), view(&state));
        ui.click("Fixture author")
            .expect("current result row is actionable");
        assert!(matches!(
            ui.into_messages().collect::<Vec<_>>().as_slice(),
            [Message::SelectChat(chat_id)] if Some(chat_id) == state.active_chat_id.as_ref()
        ));
    }

    #[test]
    fn drawer_builds_closed_chat_info_and_search_modes() {
        let mut state = sample_group_state();
        state.right_drawer = RightDrawerMode::Closed;
        drop(view(&state));

        state.right_drawer = RightDrawerMode::ChatInfo;
        drop(view(&state));
        state.theme_mode = ThemeMode::Light;
        drop(view(&state));

        state.right_drawer = RightDrawerMode::SearchInChat;
        state.search_in_chat_query = "Wayland".to_string();
        drop(view(&state));
    }
}
