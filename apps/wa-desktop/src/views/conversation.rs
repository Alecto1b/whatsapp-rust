use crate::model::{
    ChatSummary, ComposerMode, MediaAttachment, MediaBadge, MediaDownloadState, MediaKind,
    MessageContent, PollOptionView, PresenceState, QuotedMessage, ReceiptStatus, RightDrawerMode,
    ThemeMode, UiMessage,
};
use crate::state::{AppState, Message};
use crate::theme::{self, Icon, icon, layout, palette, radius, spacing, styles, typography};
use iced::border::{self, Border};
use iced::font::{self, Font};
use iced::widget::{
    button, column, container, hover, image, row, scrollable, space, stack, text, text_input,
    tooltip,
};
use iced::{Alignment, Background, Color, ContentFit, Element, Length, Padding};
use std::path::Path;

const QUICK_REACTIONS: &[&str] = &["👍", "❤️", "😂", "🔥"];

const PICKER_EMOJIS: &[&str] = &[
    "👍", "❤️", "😂", "😮", "😢", "🙏", "🔥", "🎉", "👏", "💯", "🚀", "✅", "🤝", "😊", "🤔", "👀",
];

const WAVEFORM_BAR_COUNT: usize = 26;

const fn semibold_font() -> Font {
    Font {
        weight: font::Weight::Semibold,
        ..Font::DEFAULT
    }
}

const fn italic_font() -> Font {
    Font {
        style: font::Style::Italic,
        ..Font::DEFAULT
    }
}

pub fn view(state: &AppState) -> Element<'_, Message> {
    let Some(chat) = state.active_chat() else {
        return empty_state_view(state.theme_mode);
    };

    let mode = state.theme_mode;
    let header = chat_header(state, chat);
    let timeline = message_timeline(state, chat);
    let composer = composer_area(state);

    column![
        header,
        horizontal_divider(mode),
        timeline,
        horizontal_divider(mode),
        composer,
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn horizontal_divider(mode: ThemeMode) -> Element<'static, Message> {
    container(space().width(Length::Fill).height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(styles::divider(mode))
        .into()
}

fn empty_state_view(mode: ThemeMode) -> Element<'static, Message> {
    let p = palette(mode);

    let logo_badge = container(icon(Icon::WhatsAppLogo, 40.0, p.accent))
        .width(Length::Fixed(76.0))
        .height(Length::Fixed(76.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.surface_elevated)),
            border: Border {
                color: p.border_divider,
                width: 1.0,
                radius: radius::PILL.into(),
            },
            ..Default::default()
        });

    let center_block = column![
        logo_badge,
        text("WhatsApp for Desktop (Rust)")
            .size(26.0)
            .font(semibold_font())
            .color(p.text_primary)
            .align_x(Alignment::Center),
        container(
            text(
                "Send and receive end-to-end encrypted messages with a native pure-Rust client engineered for minimal memory usage.",
            )
            .size(typography::CHAT_PREVIEW)
            .line_height(typography::LINE_HEIGHT_BODY)
            .color(p.text_secondary)
            .align_x(Alignment::Center),
        )
        .max_width(440.0),
    ]
    .spacing(spacing::MD)
    .align_x(Alignment::Center);

    let footer = row![
        icon(Icon::Lock, 13.0, p.text_muted),
        text("Your personal messages are end-to-end encrypted")
            .size(typography::E2E_NOTICE)
            .color(p.text_muted),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

    let body = column![
        space().height(Length::Fill),
        center_block,
        space().height(Length::Fill),
        container(footer).padding(Padding::from([0.0, 0.0]).bottom(spacing::XXL)),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .padding(Padding::from([spacing::LG, spacing::XXL]));

    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(styles::surface_panel(mode))
        .into()
}

fn chat_header<'a>(state: &'a AppState, chat: &'a ChatSummary) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_secs = wacore::time::now_secs();
    let is_narrow = state.window_width <= layout::BREAKPOINT_NARROW;
    let is_compact = state.window_width <= layout::BREAKPOINT_COMPACT;

    let mut left_row = row![].spacing(spacing::SM).align_y(Alignment::Center);

    if is_narrow {
        let back_btn = header_icon_button(
            mode,
            Icon::Back,
            false,
            "Back to chats",
            Message::CloseActiveChat,
        );
        left_row = left_row.push(back_btn);
    }

    let avatar = chat_avatar(
        mode,
        chat.avatar_path.as_deref(),
        &chat.title,
        chat.id.avatar_color_index(),
        layout::AVATAR_HEADER,
        matches!(chat.presence, PresenceState::Online),
    );

    let (subtitle_text, subtitle_is_accent) = header_subtitle(state, chat, now_secs);
    let subtitle_color = if subtitle_is_accent {
        p.accent
    } else {
        p.text_secondary
    };

    let mut title_row = row![
        text(chat.title.as_ref())
            .size(typography::CONV_HEADER_TITLE)
            .font(semibold_font())
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

    if chat.is_muted {
        title_row = title_row.push(icon(Icon::Mute, 14.0, p.text_muted));
    }

    let identity_text = column![
        title_row,
        text(subtitle_text)
            .size(typography::CONV_SUBTITLE)
            .color(subtitle_color)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(1.0)
    .width(Length::Fill);

    let identity_btn = button(
        row![avatar, identity_text]
            .spacing(spacing::MD)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .padding(Padding::from([spacing::XS, spacing::SM]))
    .width(Length::Fill)
    .style(styles::menu_item_button(mode))
    .on_press(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));

    left_row = left_row.push(identity_btn);

    let search_active = state.right_drawer == RightDrawerMode::SearchInChat;
    let info_active = state.right_drawer == RightDrawerMode::ChatInfo;

    let mut actions = row![].spacing(spacing::XS).align_y(Alignment::Center);
    actions = actions.push(header_icon_button(
        mode,
        Icon::Search,
        search_active,
        "Search messages",
        Message::ToggleRightDrawer(RightDrawerMode::SearchInChat),
    ));

    if !is_compact {
        actions = actions
            .push(header_icon_button(
                mode,
                Icon::Pin,
                chat.is_pinned,
                if chat.is_pinned {
                    "Unpin chat"
                } else {
                    "Pin chat"
                },
                Message::TogglePinChat(chat.id.clone()),
            ))
            .push(header_icon_button(
                mode,
                Icon::Mute,
                chat.is_muted,
                if chat.is_muted {
                    "Unmute notifications"
                } else {
                    "Mute notifications"
                },
                Message::ToggleMuteChat(chat.id.clone()),
            ))
            .push(header_icon_button(
                mode,
                Icon::Archived,
                chat.is_archived,
                if chat.is_archived {
                    "Unarchive chat"
                } else {
                    "Archive chat"
                },
                Message::ToggleArchiveChat(chat.id.clone()),
            ))
            .push(header_icon_button(
                mode,
                Icon::Trash,
                false,
                "Clear chat",
                Message::ClearChat(chat.id.clone()),
            ));
    }

    actions = actions.push(header_icon_button(
        mode,
        Icon::Info,
        info_active,
        if chat.is_group {
            "Group info"
        } else {
            "Contact info"
        },
        Message::ToggleRightDrawer(RightDrawerMode::ChatInfo),
    ));

    if is_compact {
        actions = actions.push(header_icon_button(
            mode,
            Icon::MoreVert,
            info_active,
            "Chat menu & actions",
            Message::ToggleRightDrawer(RightDrawerMode::ChatInfo),
        ));
    }

    let content = row![left_row.width(Length::Fill), actions]
        .spacing(spacing::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fill);

    container(content)
        .width(Length::Fill)
        .height(Length::Fixed(layout::HEADER_HEIGHT))
        .padding(Padding::from([0.0, spacing::MD]))
        .style(styles::surface_header(mode))
        .into()
}

fn header_icon_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    highlighted: bool,
    tip: &'a str,
    on_press: Message,
) -> Element<'a, Message> {
    let p = palette(mode);
    let tint = if highlighted {
        p.accent
    } else {
        p.text_secondary
    };
    let btn = button(
        container(icon(kind, 19.0, tint))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(36.0))
    .height(Length::Fixed(36.0))
    .padding(0)
    .style(styles::rail_icon_button(mode, highlighted))
    .on_press(on_press);

    tooltip(
        btn,
        container(text(tip).size(12.0).color(p.text_primary))
            .padding(Padding::from([4.0, 8.0]))
            .style(styles::context_menu(mode)),
        tooltip::Position::Bottom,
    )
    .gap(6.0)
    .into()
}

fn header_subtitle(state: &AppState, chat: &ChatSummary, now_secs: i64) -> (String, bool) {
    match &chat.presence {
        PresenceState::Online => ("online".to_string(), true),
        PresenceState::Typing { sender } => {
            let label = if chat.is_group
                && let Some(name) = sender.as_deref()
            {
                format!("{name} is typing...")
            } else {
                "typing...".to_string()
            };
            (label, true)
        }
        PresenceState::RecordingAudio { sender } => {
            let label = if chat.is_group
                && let Some(name) = sender.as_deref()
            {
                format!("{name} is recording audio...")
            } else {
                "recording audio...".to_string()
            };
            (label, true)
        }
        PresenceState::LastSeen(ts) => (format_last_seen(*ts, now_secs), false),
        PresenceState::Unknown => {
            if chat.is_group {
                if let Some(details) = &state.active_details
                    && details.chat_id == chat.id
                    && !details.participants.is_empty()
                {
                    let preview = format_participants_preview(&details.participants);
                    return (preview, false);
                }
                ("Click here for group info".to_string(), false)
            } else if let Some(details) = &state.active_details
                && details.chat_id == chat.id
                && !details.subtitle.is_empty()
            {
                (details.subtitle.clone(), false)
            } else {
                ("Click here for contact info".to_string(), false)
            }
        }
    }
}

fn format_participants_preview(participants: &[crate::model::GroupParticipantInfo]) -> String {
    const MAX_NAMES: usize = 4;
    let names: Vec<&str> = participants
        .iter()
        .take(MAX_NAMES)
        .map(|p| p.display_name.as_ref())
        .collect();
    if participants.len() > MAX_NAMES {
        format!(
            "{}, +{} more",
            names.join(", "),
            participants.len() - MAX_NAMES
        )
    } else {
        names.join(", ")
    }
}

fn chat_avatar<'a>(
    mode: ThemeMode,
    avatar_path: Option<&'a Path>,
    title: &str,
    color_idx: usize,
    size: f32,
    is_online: bool,
) -> Element<'a, Message> {
    let base: Element<'a, Message> = if let Some(path) = avatar_path
        && path.is_file()
    {
        image(image::Handle::from_path(path))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .content_fit(ContentFit::Cover)
            .border_radius(radius::PILL)
            .into()
    } else {
        let (_bg, fg) = theme::avatar_colors(mode, color_idx);
        container(
            text(initials(title))
                .size((size * 0.36).max(12.0))
                .font(semibold_font())
                .color(fg),
        )
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(styles::avatar_circle(mode, color_idx))
        .into()
    };

    if !is_online {
        return base;
    }

    let dot = container(
        space()
            .width(Length::Fixed(10.0))
            .height(Length::Fixed(10.0)),
    )
    .width(Length::Fixed(10.0))
    .height(Length::Fixed(10.0))
    .style(styles::online_dot(mode));

    let dot_layer = container(dot)
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .align_x(Alignment::End)
        .align_y(Alignment::End);

    stack![base, dot_layer]
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

fn message_timeline<'a>(state: &'a AppState, chat: &'a ChatSummary) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_secs = wacore::time::now_secs();
    let max_bubble_width = bubble_max_width(state.window_width);
    let horizontal_pad = if state.window_width <= layout::BREAKPOINT_NARROW {
        spacing::MD
    } else {
        spacing::XXL
    };

    let mut feed = column![].width(Length::Fill);

    if state.has_more_local_messages {
        let load_label = if state.loading_older_messages {
            "Loading older messages..."
        } else {
            "Load older messages"
        };
        let mut load_btn = button(
            text(load_label)
                .size(typography::DATE_PILL)
                .font(semibold_font()),
        )
        .padding(Padding::from([6.0, 14.0]))
        .style(styles::secondary_pill_button(mode));

        if !state.loading_older_messages {
            load_btn = load_btn.on_press(Message::LoadOlderMessages);
        }

        feed = feed.push(
            container(load_btn)
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding(Padding::from([0.0, 0.0]).bottom(spacing::SM)),
        );
    }

    let e2e_banner = container(
        row![
            icon(Icon::Lock, 12.0, p.bubble_e2e_fg),
            text("Messages and calls are end-to-end encrypted. Only people in this chat can read, listen to, or share them.")
                .size(typography::E2E_NOTICE)
                .color(p.bubble_e2e_fg)
                .align_x(Alignment::Center),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .max_width(480.0)
    .padding(Padding::from([6.0, 12.0]))
    .style(styles::e2e_notice_banner(mode));

    feed = feed.push(
        container(e2e_banner)
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(Padding::from([spacing::XS, 0.0]).bottom(spacing::MD)),
    );

    let mut prev_day: Option<i64> = None;
    let mut prev_sender: Option<(&str, bool)> = None;

    for msg in &state.messages {
        let msg_day = msg.timestamp.div_euclid(86_400);
        if prev_day != Some(msg_day) {
            let label = format_date_separator(msg.timestamp, now_secs);
            let pill = container(
                text(label)
                    .size(typography::DATE_PILL)
                    .color(p.text_secondary),
            )
            .padding(Padding::from([5.0, 12.0]))
            .style(styles::date_separator_pill(mode));
            feed = feed.push(
                container(pill)
                    .width(Length::Fill)
                    .center_x(Length::Fill)
                    .padding(Padding::from([spacing::MD, 0.0]).bottom(spacing::SM)),
            );
            prev_day = Some(msg_day);
            prev_sender = None;
        }

        if let MessageContent::System(notice) = &msg.content {
            let pill = container(
                text(notice.as_str())
                    .size(typography::DATE_PILL)
                    .color(p.text_secondary)
                    .shaping(text::Shaping::Advanced)
                    .align_x(Alignment::Center),
            )
            .max_width(460.0)
            .padding(Padding::from([5.0, 12.0]))
            .style(styles::date_separator_pill(mode));
            feed = feed.push(
                container(pill)
                    .width(Length::Fill)
                    .center_x(Length::Fill)
                    .padding(Padding::from([spacing::SM, 0.0])),
            );
            prev_sender = None;
            continue;
        }

        let sender_key = (msg.sender_jid.as_ref(), msg.from_me);
        let is_first_in_group = prev_sender != Some(sender_key);
        let top_gap = if is_first_in_group {
            spacing::SM
        } else {
            spacing::XXS
        };

        let row_widget = message_row(
            mode,
            chat.is_group,
            msg,
            is_first_in_group,
            max_bubble_width,
        );
        let bottom_gap = if msg.reactions.is_empty() {
            0.0
        } else {
            spacing::XS
        };

        feed = feed.push(
            container(row_widget)
                .width(Length::Fill)
                .padding(Padding::new(0.0).top(top_gap).bottom(bottom_gap)),
        );
        prev_sender = Some(sender_key);
    }

    let scroll = scrollable(
        container(feed)
            .width(Length::Fill)
            .padding(Padding::from([spacing::MD, horizontal_pad])),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .anchor_bottom()
    .style(styles::scrollbar(mode));

    stack![theme::wallpaper::view(mode), scroll]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn bubble_max_width(window_width: f32) -> f32 {
    (window_width * 0.48).clamp(260.0, 560.0)
}

fn message_row<'a>(
    mode: ThemeMode,
    is_group: bool,
    msg: &'a UiMessage,
    is_first_in_group: bool,
    max_bubble_width: f32,
) -> Element<'a, Message> {
    let bubble = message_bubble(mode, is_group, msg, is_first_in_group, max_bubble_width);

    let mut stack_col = column![bubble].spacing(spacing::XXS);
    if !msg.reactions.is_empty() {
        let pills = reaction_pills_row(mode, msg);
        let aligned_pills = container(pills)
            .padding(Padding::from([0.0, spacing::SM]))
            .align_x(if msg.from_me {
                Alignment::End
            } else {
                Alignment::Start
            });
        stack_col = stack_col.push(aligned_pills);
    }

    let aligned_row = container(stack_col)
        .width(Length::Fill)
        .align_x(if msg.from_me {
            Alignment::End
        } else {
            Alignment::Start
        });

    if matches!(msg.content, MessageContent::Revoked) {
        return aligned_row.into();
    }

    let action_strip = message_action_strip(mode, msg);
    let action_overlay = container(action_strip)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(if msg.from_me {
            Alignment::Start
        } else {
            Alignment::End
        })
        .align_y(Alignment::Center)
        .padding(Padding::from([0.0, spacing::XS]));

    hover(aligned_row, action_overlay)
}

fn message_bubble<'a>(
    mode: ThemeMode,
    is_group: bool,
    msg: &'a UiMessage,
    is_first_in_group: bool,
    max_bubble_width: f32,
) -> Element<'a, Message> {
    let p = palette(mode);
    let mut body = column![].spacing(spacing::XS);

    if msg.is_forwarded {
        body = body.push(
            row![
                icon(Icon::Forward, 12.0, p.text_muted),
                text("Forwarded")
                    .size(11.5)
                    .font(italic_font())
                    .color(p.text_muted),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
        );
    }

    if is_group && !msg.from_me && is_first_in_group {
        body = body.push(
            text(msg.sender_name.as_ref())
                .size(typography::QUOTE_SENDER)
                .font(semibold_font())
                .color(theme::sender_name_color(mode, msg.sender_color_idx))
                .shaping(text::Shaping::Advanced),
        );
    }

    if let Some(quoted) = &msg.quoted {
        body = body.push(quoted_reply_box(mode, msg.from_me, quoted));
    }

    if should_inline_metadata(&msg.content) {
        body = body.push(
            row![message_content_view(mode, msg), metadata_row(mode, msg),]
                .spacing(spacing::MD)
                .align_y(Alignment::End),
        );
    } else {
        body = body.push(message_content_view(mode, msg));
        body = body.push(
            container(metadata_row(mode, msg))
                .width(Length::Fill)
                .align_x(Alignment::End),
        );
    }

    container(body)
        .width(Length::Shrink)
        .max_width(max_bubble_width)
        .padding(Padding::from([6.0, 10.0]))
        .style(styles::message_bubble(mode, msg.from_me, is_first_in_group))
        .into()
}

fn should_inline_metadata(content: &MessageContent) -> bool {
    let MessageContent::Text(body) = content else {
        return false;
    };
    let longest_line = body
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    (!body.contains('\n') && longest_line <= 44) || longest_line < 12
}

fn quoted_reply_box<'a>(
    mode: ThemeMode,
    from_me: bool,
    quoted: &'a QuotedMessage,
) -> Element<'a, Message> {
    let p = palette(mode);
    let bar = container(
        space()
            .width(Length::Fixed(3.5))
            .height(Length::Fixed(36.0)),
    )
    .width(Length::Fixed(3.5))
    .height(Length::Fixed(36.0))
    .style(styles::quoted_reply_bar(mode, quoted.sender_color_idx));

    let mut preview_row = row![].spacing(spacing::XS).align_y(Alignment::Center);
    if let Some(badge) = quoted.media_badge {
        preview_row = preview_row.push(icon(media_badge_icon(badge), 12.0, p.text_secondary));
    }
    preview_row = preview_row.push(
        text(truncate_preview(&quoted.preview, 96))
            .size(typography::QUOTE_BODY)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    );

    let text_col = column![
        text(quoted.sender_name.as_ref())
            .size(typography::QUOTE_SENDER)
            .font(semibold_font())
            .color(theme::quote_bar_color(mode, quoted.sender_color_idx))
            .shaping(text::Shaping::Advanced),
        preview_row,
    ]
    .spacing(2.0)
    .padding(Padding::from([4.0, 8.0]));

    container(row![bar, text_col].align_y(Alignment::Center))
        .style(styles::quoted_reply_box(mode, from_me))
        .into()
}

fn message_content_view<'a>(mode: ThemeMode, msg: &'a UiMessage) -> Element<'a, Message> {
    let p = palette(mode);
    match &msg.content {
        MessageContent::Text(body) => text(body.as_str())
            .size(typography::MESSAGE_BODY)
            .line_height(typography::LINE_HEIGHT_BODY)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into(),
        MessageContent::Media {
            attachment,
            caption,
        } => media_content_view(mode, msg, attachment, caption.as_deref()),
        MessageContent::Poll {
            question,
            options,
            total_votes,
        } => poll_content_view(mode, question, options, *total_votes),
        MessageContent::Revoked => row![
            icon(Icon::Block, 14.0, p.text_muted),
            text("This message was deleted")
                .size(typography::MESSAGE_BODY)
                .font(italic_font())
                .color(p.text_muted),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .into(),
        MessageContent::System(notice) => text(notice.as_str())
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .into(),
        MessageContent::Unsupported(label) => {
            let fallback = if label.is_empty() {
                "Unsupported message"
            } else {
                label.as_str()
            };
            row![
                icon(Icon::Info, 14.0, p.text_muted),
                text(fallback)
                    .size(typography::MESSAGE_BODY)
                    .font(italic_font())
                    .color(p.text_muted)
                    .shaping(text::Shaping::Advanced),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center)
            .into()
        }
    }
}

fn media_content_view<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
    caption: Option<&'a str>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let card: Element<'a, Message> = match attachment.kind {
        MediaKind::Image | MediaKind::Sticker => image_media_card(mode, msg, attachment),
        MediaKind::Video => video_media_card(mode, msg, attachment),
        MediaKind::VoiceNote | MediaKind::Audio => voice_audio_card(mode, msg, attachment),
        MediaKind::Document => document_media_card(mode, msg, attachment),
    };

    let Some(cap) = caption.filter(|c| !c.trim().is_empty()) else {
        return card;
    };

    column![
        card,
        text(cap)
            .size(typography::MESSAGE_BODY)
            .line_height(typography::LINE_HEIGHT_BODY)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(spacing::XS)
    .into()
}

fn image_media_card<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
) -> Element<'a, Message> {
    let p = palette(mode);
    let is_sticker = attachment.kind == MediaKind::Sticker;
    let preview_path = attachment
        .local_path
        .as_deref()
        .filter(|path| path.is_file())
        .or_else(|| {
            attachment
                .thumb_path
                .as_deref()
                .filter(|path| path.is_file())
        });

    if let Some(path) = preview_path {
        let (max_w, max_h) = if is_sticker {
            (164.0, 164.0)
        } else {
            (300.0, 240.0)
        };
        let img = image(image::Handle::from_path(path))
            .width(Length::Fixed(max_w))
            .height(Length::Fixed(max_h))
            .content_fit(if is_sticker {
                ContentFit::Contain
            } else {
                ContentFit::Cover
            })
            .border_radius(radius::BUBBLE);

        return button(img)
            .padding(0)
            .style(styles::menu_item_button(mode))
            .on_press(Message::OpenLightbox(path.to_path_buf()))
            .into();
    }

    let size_label = attachment
        .file_size_bytes
        .map(format_file_size)
        .unwrap_or_else(|| {
            if is_sticker {
                "Sticker".to_string()
            } else {
                "Photo".to_string()
            }
        });

    let placeholder_col = column![
        icon(Icon::Image, 30.0, p.text_secondary),
        text(if is_sticker { "Sticker" } else { "Photo" })
            .size(typography::CHAT_PREVIEW)
            .font(semibold_font())
            .color(p.text_primary),
        text(size_label)
            .size(typography::DATE_PILL)
            .color(p.text_secondary),
        media_download_pill(mode, msg, &attachment.download_state),
    ]
    .spacing(spacing::XS)
    .align_x(Alignment::Center);

    container(placeholder_col)
        .width(Length::Fixed(if is_sticker { 164.0 } else { 264.0 }))
        .height(Length::Fixed(if is_sticker { 148.0 } else { 160.0 }))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(spacing::MD)
        .style(styles::media_card(mode, msg.from_me))
        .into()
}

fn video_media_card<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
) -> Element<'a, Message> {
    let p = palette(mode);
    let duration_label = format_duration(attachment.duration_secs.unwrap_or(0));
    let thumb_path = attachment
        .thumb_path
        .as_deref()
        .filter(|path| path.is_file());

    let play_circle = container(icon(Icon::Play, 22.0, Color::WHITE))
        .width(Length::Fixed(46.0))
        .height(Length::Fixed(46.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_theme| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.58))),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });

    let duration_badge = container(
        row![
            icon(Icon::Video, 11.0, Color::WHITE),
            text(duration_label).size(11.0).color(Color::WHITE),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([2.0, 7.0]))
    .style(move |_theme| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.0, 0.0, 0.0, 0.62))),
        border: border::rounded(radius::PILL),
        ..Default::default()
    });

    if let Some(path) = thumb_path {
        let thumb = image(image::Handle::from_path(path))
            .width(Length::Fixed(280.0))
            .height(Length::Fixed(164.0))
            .content_fit(ContentFit::Cover)
            .border_radius(radius::BUBBLE);

        let overlay = container(play_circle)
            .width(Length::Fixed(280.0))
            .height(Length::Fixed(164.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center);

        let badge_layer = container(duration_badge)
            .width(Length::Fixed(280.0))
            .height(Length::Fixed(164.0))
            .padding(spacing::SM)
            .align_x(Alignment::Start)
            .align_y(Alignment::End);

        return button(stack![thumb, overlay, badge_layer])
            .padding(0)
            .style(styles::menu_item_button(mode))
            .on_press(Message::DownloadMedia(msg.id.clone()))
            .into();
    }

    let size_part = attachment
        .file_size_bytes
        .map(format_file_size)
        .unwrap_or_else(|| "Video".to_string());

    let content = column![
        play_circle,
        row![
            duration_badge,
            text(size_part)
                .size(typography::DATE_PILL)
                .color(p.text_secondary),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
        media_download_pill(mode, msg, &attachment.download_state),
    ]
    .spacing(spacing::SM)
    .align_x(Alignment::Center);

    container(content)
        .width(Length::Fixed(268.0))
        .height(Length::Fixed(158.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(spacing::MD)
        .style(styles::media_card(mode, msg.from_me))
        .into()
}

fn voice_audio_card<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
) -> Element<'a, Message> {
    let p = palette(mode);
    let is_voice = attachment.kind == MediaKind::VoiceNote;
    let is_ready = matches!(attachment.download_state, MediaDownloadState::Ready)
        || attachment.local_path.as_deref().is_some_and(Path::is_file);
    let action_icon = if is_ready { Icon::Play } else { Icon::Download };

    let play_btn = button(
        container(icon(
            action_icon,
            16.0,
            if msg.from_me {
                p.text_primary
            } else {
                p.accent
            },
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill),
    )
    .width(Length::Fixed(34.0))
    .height(Length::Fixed(34.0))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(Message::DownloadMedia(msg.id.clone()));

    let samples = waveform_samples(&attachment.waveform, msg.id.as_ref());
    let mut wave_row = row![].spacing(2.5).align_y(Alignment::Center);
    for (idx, level) in samples.into_iter().enumerate() {
        let bar_height = 4.0 + (f32::from(level) / 100.0) * 18.0;
        let bar_color = if idx < WAVEFORM_BAR_COUNT / 3 {
            p.ptt_wave_played
        } else {
            p.ptt_wave_unplayed
        };
        wave_row = wave_row.push(
            container(
                space()
                    .width(Length::Fixed(2.5))
                    .height(Length::Fixed(bar_height)),
            )
            .width(Length::Fixed(2.5))
            .height(Length::Fixed(bar_height))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(bar_color)),
                border: border::rounded(radius::PILL),
                ..Default::default()
            }),
        );
    }

    let duration_label = format_duration(attachment.duration_secs.unwrap_or(0));
    let kind_icon = if is_voice { Icon::Mic } else { Icon::Audio };

    let meta_col = column![
        text(duration_label)
            .size(typography::BUBBLE_TIME)
            .color(p.text_secondary),
        icon(kind_icon, 13.0, p.accent),
    ]
    .spacing(2.0)
    .align_x(Alignment::End);

    container(
        row![play_btn, wave_row, space().width(Length::Fill), meta_col]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(268.0))
    .padding(Padding::from([8.0, 10.0]))
    .style(styles::voice_note_card(mode, msg.from_me))
    .into()
}

fn document_media_card<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    attachment: &'a MediaAttachment,
) -> Element<'a, Message> {
    let p = palette(mode);
    let file_name = attachment.file_name.as_deref().unwrap_or("Document");
    let ext = document_extension(file_name, &attachment.mime_type);
    let badge_bg = document_badge_color(&ext, p);

    let badge = container(
        text(ext.clone())
            .size(10.5)
            .font(semibold_font())
            .color(Color::WHITE),
    )
    .width(Length::Fixed(38.0))
    .height(Length::Fixed(42.0))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(badge_bg)),
        border: border::rounded(radius::QUOTE),
        ..Default::default()
    });

    let size_part = attachment
        .file_size_bytes
        .map(format_file_size)
        .unwrap_or_else(|| "File".to_string());
    let subtitle = format!("{size_part} · {ext}");

    let info_col = column![
        text(file_name)
            .size(typography::CHAT_PREVIEW)
            .font(semibold_font())
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
        text(subtitle)
            .size(typography::DATE_PILL)
            .color(p.text_secondary),
    ]
    .spacing(2.0)
    .width(Length::Fill);

    let trailing: Element<'a, Message> = match &attachment.download_state {
        MediaDownloadState::Ready => container(icon(Icon::CheckSingle, 16.0, p.accent))
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(32.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into(),
        MediaDownloadState::Downloading => container(icon(Icon::Clock, 16.0, p.text_secondary))
            .width(Length::Fixed(32.0))
            .height(Length::Fixed(32.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into(),
        MediaDownloadState::RemoteAvailable | MediaDownloadState::Failed(_) => button(
            container(icon(Icon::Download, 16.0, p.text_secondary))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill),
        )
        .width(Length::Fixed(32.0))
        .height(Length::Fixed(32.0))
        .padding(0)
        .style(styles::icon_button(mode))
        .on_press(Message::DownloadMedia(msg.id.clone()))
        .into(),
    };

    container(
        row![badge, info_col, trailing]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(292.0))
    .padding(Padding::from([10.0, 12.0]))
    .style(styles::document_card(mode, msg.from_me))
    .into()
}

fn media_download_pill<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    state: &MediaDownloadState,
) -> Element<'a, Message> {
    let p = palette(mode);
    match state {
        MediaDownloadState::Ready => text("Ready")
            .size(typography::BUBBLE_TIME)
            .color(p.accent)
            .into(),
        MediaDownloadState::Downloading => row![
            icon(Icon::Clock, 12.0, p.text_secondary),
            text("Downloading...")
                .size(typography::BUBBLE_TIME)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .into(),
        MediaDownloadState::RemoteAvailable | MediaDownloadState::Failed(_) => {
            let label = if matches!(state, MediaDownloadState::Failed(_)) {
                "Retry"
            } else {
                "Download"
            };
            button(
                row![
                    icon(Icon::Download, 13.0, p.text_primary),
                    text(label).size(typography::DATE_PILL),
                ]
                .spacing(spacing::XS)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([4.0, 10.0]))
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::DownloadMedia(msg.id.clone()))
            .into()
        }
    }
}

fn poll_content_view<'a>(
    mode: ThemeMode,
    question: &'a str,
    options: &'a [PollOptionView],
    total_votes: u32,
) -> Element<'a, Message> {
    let p = palette(mode);
    let mut col = column![
        row![
            icon(Icon::Poll, 16.0, p.accent),
            text(question)
                .size(typography::MESSAGE_BODY)
                .font(semibold_font())
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    ]
    .spacing(spacing::SM)
    .width(Length::Fixed(272.0));

    let denom = total_votes.max(1) as f32;
    for opt in options {
        let ratio = (opt.votes as f32 / denom).clamp(0.0, 1.0);
        let fill_w = (ratio * 244.0).max(if opt.votes > 0 { 6.0 } else { 0.0 });
        let bar_color = if opt.selected_by_me {
            p.accent
        } else {
            p.accent_alt
        };

        let header = row![
            text(opt.name.as_str())
                .size(typography::CHAT_PREVIEW)
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced)
                .width(Length::Fill),
            text(opt.votes.to_string())
                .size(typography::DATE_PILL)
                .font(semibold_font())
                .color(if opt.selected_by_me {
                    p.accent
                } else {
                    p.text_secondary
                }),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center);

        let track = container(
            container(
                space()
                    .width(Length::Fixed(fill_w))
                    .height(Length::Fixed(6.0)),
            )
            .width(Length::Fixed(fill_w))
            .height(Length::Fixed(6.0))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(bar_color)),
                border: border::rounded(radius::PILL),
                ..Default::default()
            }),
        )
        .width(Length::Fixed(244.0))
        .height(Length::Fixed(6.0))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.border_divider)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        });

        col = col.push(column![header, track].spacing(spacing::XS));
    }

    let vote_label = if total_votes == 1 {
        "1 vote".to_string()
    } else {
        format!("{total_votes} votes")
    };
    col = col.push(
        text(vote_label)
            .size(typography::BUBBLE_TIME)
            .color(p.text_muted),
    );

    col.into()
}

fn metadata_row(mode: ThemeMode, msg: &UiMessage) -> Element<'static, Message> {
    let p = palette(mode);
    let mut meta = row![].spacing(spacing::XS).align_y(Alignment::Center);

    if msg.is_edited {
        meta = meta.push(
            text("Edited")
                .size(typography::BUBBLE_TIME)
                .color(p.text_muted),
        );
    }

    if msg.is_starred {
        meta = meta.push(icon(Icon::Star, 11.0, p.warning));
    }

    meta = meta.push(
        text(format_hh_mm(msg.timestamp))
            .size(typography::BUBBLE_TIME)
            .color(p.text_secondary),
    );

    if msg.from_me {
        let (tick_icon, tick_color) = match msg.receipt {
            ReceiptStatus::Pending => (Icon::Clock, p.text_muted),
            ReceiptStatus::Sent => (Icon::CheckSingle, p.text_secondary),
            ReceiptStatus::Delivered => (Icon::CheckDouble, p.text_secondary),
            ReceiptStatus::Read | ReceiptStatus::Played => (Icon::CheckDouble, p.tick_read),
            ReceiptStatus::Failed => (Icon::Info, p.danger),
        };
        meta = meta.push(icon(tick_icon, 14.0, tick_color));
    }

    meta.into()
}

fn reaction_pills_row<'a>(mode: ThemeMode, msg: &'a UiMessage) -> Element<'a, Message> {
    let mut pills = row![].spacing(spacing::XS).align_y(Alignment::Center);
    for reaction in &msg.reactions {
        let label = if reaction.count > 1 {
            format!("{} {}", reaction.emoji, reaction.count)
        } else {
            reaction.emoji.clone()
        };
        let pill = button(text(label).size(12.0).shaping(text::Shaping::Advanced))
            .padding(Padding::from([2.0, 7.0]))
            .style(styles::reaction_pill(mode, reaction.from_me))
            .on_press(Message::SendReaction {
                message_id: msg.id.clone(),
                emoji: reaction.emoji.clone(),
            });
        pills = pills.push(pill);
    }
    pills.into()
}

fn message_action_strip<'a>(mode: ThemeMode, msg: &'a UiMessage) -> Element<'a, Message> {
    let p = palette(mode);
    let mut strip = row![].spacing(2.0).align_y(Alignment::Center);

    for &emoji in QUICK_REACTIONS {
        let btn = button(text(emoji).size(13.0).shaping(text::Shaping::Advanced))
            .padding(Padding::from([3.0, 5.0]))
            .style(styles::icon_button(mode))
            .on_press(Message::SendReaction {
                message_id: msg.id.clone(),
                emoji: emoji.to_string(),
            });
        strip = strip.push(btn);
    }

    strip = strip.push(
        container(
            space()
                .width(Length::Fixed(1.0))
                .height(Length::Fixed(16.0)),
        )
        .width(Length::Fixed(1.0))
        .height(Length::Fixed(16.0))
        .style(styles::divider(mode)),
    );

    let quoted = build_quoted_message(msg);
    strip = strip.push(mini_action_icon(
        mode,
        Icon::Reply,
        p.text_secondary,
        Message::StartReply(quoted),
    ));

    strip = strip.push(mini_action_icon(
        mode,
        Icon::Star,
        if msg.is_starred {
            p.warning
        } else {
            p.text_secondary
        },
        Message::ToggleStarMessage(msg.id.clone()),
    ));

    if msg.from_me
        && let MessageContent::Text(original_text) = &msg.content
    {
        strip = strip.push(mini_action_icon(
            mode,
            Icon::Edit,
            p.text_secondary,
            Message::StartEdit {
                message_id: msg.id.clone(),
                original_text: original_text.clone(),
            },
        ));
    }

    if msg.from_me {
        strip = strip.push(mini_action_icon(
            mode,
            Icon::Trash,
            p.danger,
            Message::RevokeMessage(msg.id.clone()),
        ));
    }

    strip = strip.push(mini_action_icon(
        mode,
        Icon::Close,
        p.text_secondary,
        Message::DeleteMessageForMe(msg.id.clone()),
    ));

    container(strip)
        .padding(Padding::from([3.0, 6.0]))
        .style(styles::context_menu(mode))
        .into()
}

fn mini_action_icon(
    mode: ThemeMode,
    kind: Icon,
    tint: Color,
    on_press: Message,
) -> Element<'static, Message> {
    button(
        container(icon(kind, 14.0, tint))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(26.0))
    .height(Length::Fixed(26.0))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(on_press)
    .into()
}

fn composer_area(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let mut tray_col = column![].width(Length::Fill);

    if let Some(strip) = composer_mode_strip(mode, &state.composer_mode) {
        tray_col = tray_col.push(
            container(strip)
                .width(Length::Fill)
                .padding(Padding::from([spacing::SM, spacing::LG]).bottom(0.0)),
        );
    }

    if state.emoji_picker_open {
        let mut emoji_row = row![].spacing(spacing::XS).align_y(Alignment::Center);
        for &emoji in PICKER_EMOJIS {
            let btn = button(text(emoji).size(18.0).shaping(text::Shaping::Advanced))
                .padding(Padding::from([4.0, 6.0]))
                .style(styles::icon_button(mode))
                .on_press(Message::InsertEmoji(emoji.to_string()));
            emoji_row = emoji_row.push(btn);
        }

        let picker_bar = container(
            scrollable(emoji_row)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::hidden(),
                ))
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::XS, spacing::SM]))
        .style(styles::context_menu(mode));

        tray_col = tray_col.push(
            container(picker_bar)
                .width(Length::Fill)
                .padding(Padding::from([spacing::SM, spacing::LG]).bottom(0.0)),
        );
    }

    let attach_icon = container(icon(Icon::Plus, 20.0, p.text_secondary))
        .width(Length::Fixed(34.0))
        .height(Length::Fixed(34.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    let attach_btn = tooltip(
        attach_icon,
        container(text("Attach media").size(12.0).color(p.text_primary))
            .padding(Padding::from([4.0, 8.0]))
            .style(styles::context_menu(mode)),
        tooltip::Position::Top,
    )
    .gap(6.0);

    let emoji_btn = button(
        container(icon(
            Icon::Emoji,
            20.0,
            if state.emoji_picker_open {
                p.accent
            } else {
                p.text_secondary
            },
        ))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill),
    )
    .width(Length::Fixed(34.0))
    .height(Length::Fixed(34.0))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(Message::ToggleEmojiPicker);

    let placeholder = match state.composer_mode {
        ComposerMode::Editing { .. } => "Edit message",
        ComposerMode::Normal | ComposerMode::ReplyingTo(_) => "Type a message",
    };

    let input = text_input(placeholder, &state.composer_text)
        .size(typography::COMPOSER)
        .padding(Padding::from([8.0, 6.0]))
        .width(Length::Fill)
        .style(styles::composer_input_borderless(mode))
        .on_input(Message::ComposerInputChanged)
        .on_submit(Message::SendComposerMessage);

    let has_draft = !state.composer_text.trim().is_empty();
    let send_icon = if has_draft { Icon::Send } else { Icon::Mic };
    let send_btn = button(
        container(icon(send_icon, 18.0, p.on_accent))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(36.0))
    .height(Length::Fixed(36.0))
    .padding(0)
    .style(styles::send_button(mode))
    .on_press(Message::SendComposerMessage);

    let pill = container(
        row![attach_btn, emoji_btn, input, send_btn]
            .spacing(spacing::XS)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::COMPOSER_INPUT_HEIGHT))
    .padding(Padding::from([4.0, 6.0]))
    .center_y(Length::Fixed(layout::COMPOSER_INPUT_HEIGHT))
    .style(styles::composer_pill(mode));

    let main_tray = container(pill)
        .width(Length::Fill)
        .height(Length::Fixed(layout::COMPOSER_TRAY_HEIGHT))
        .padding(Padding::from([spacing::SM, spacing::LG]))
        .center_y(Length::Fixed(layout::COMPOSER_TRAY_HEIGHT));

    tray_col = tray_col.push(main_tray);

    container(tray_col)
        .width(Length::Fill)
        .style(styles::composer_tray(mode))
        .into()
}

fn composer_mode_strip<'a>(
    mode: ThemeMode,
    composer_mode: &'a ComposerMode,
) -> Option<Element<'a, Message>> {
    let p = palette(mode);
    let (title, title_color, snippet, bar_style): (String, Color, String, usize) =
        match composer_mode {
            ComposerMode::Normal => return None,
            ComposerMode::ReplyingTo(quoted) => (
                quoted.sender_name.to_string(),
                theme::quote_bar_color(mode, quoted.sender_color_idx),
                truncate_preview(&quoted.preview, 110),
                quoted.sender_color_idx,
            ),
            ComposerMode::Editing { original_text, .. } => (
                "Editing message".to_string(),
                p.accent,
                truncate_preview(original_text, 110),
                0,
            ),
        };

    let bar = container(
        space()
            .width(Length::Fixed(3.5))
            .height(Length::Fixed(34.0)),
    )
    .width(Length::Fixed(3.5))
    .height(Length::Fixed(34.0))
    .style(styles::quoted_reply_bar(mode, bar_style));

    let details = column![
        text(title)
            .size(typography::QUOTE_SENDER)
            .font(semibold_font())
            .color(title_color)
            .shaping(text::Shaping::Advanced),
        text(snippet)
            .size(typography::QUOTE_BODY)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(2.0)
    .width(Length::Fill);

    let cancel_btn = button(
        container(icon(Icon::Close, 16.0, p.text_secondary))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(30.0))
    .height(Length::Fixed(30.0))
    .padding(0)
    .style(styles::icon_button(mode))
    .on_press(Message::CancelComposerMode);

    Some(
        container(
            row![bar, details, cancel_btn]
                .spacing(spacing::SM)
                .align_y(Alignment::Center)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .style(styles::composer_reply_strip(mode))
        .into(),
    )
}

fn build_quoted_message(msg: &UiMessage) -> QuotedMessage {
    let (preview, media_badge) = match &msg.content {
        MessageContent::Text(body) => (truncate_preview(body, 96), None),
        MessageContent::Media {
            attachment,
            caption,
        } => {
            let badge = match attachment.kind {
                MediaKind::Image => MediaBadge::Image,
                MediaKind::Video => MediaBadge::Video,
                MediaKind::Audio => MediaBadge::Audio,
                MediaKind::VoiceNote => MediaBadge::VoiceNote,
                MediaKind::Document => MediaBadge::Document,
                MediaKind::Sticker => MediaBadge::Sticker,
            };
            let fallback = match attachment.kind {
                MediaKind::Image => "Photo",
                MediaKind::Video => "Video",
                MediaKind::Audio => "Audio",
                MediaKind::VoiceNote => "Voice message",
                MediaKind::Document => attachment.file_name.as_deref().unwrap_or("Document"),
                MediaKind::Sticker => "Sticker",
            };
            let text = caption
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .unwrap_or(fallback);
            (truncate_preview(text, 96), Some(badge))
        }
        MessageContent::Poll { question, .. } => {
            (truncate_preview(question, 96), Some(MediaBadge::Poll))
        }
        MessageContent::System(s) => (truncate_preview(s, 96), None),
        MessageContent::Revoked => (
            "This message was deleted".to_string(),
            Some(MediaBadge::Deleted),
        ),
        MessageContent::Unsupported(u) => (truncate_preview(u, 96), None),
    };

    QuotedMessage {
        message_id: msg.id.clone(),
        sender_name: if msg.from_me {
            "You".into()
        } else {
            msg.sender_name.clone()
        },
        sender_color_idx: msg.sender_color_idx,
        preview,
        media_badge,
    }
}

const fn media_badge_icon(badge: MediaBadge) -> Icon {
    match badge {
        MediaBadge::Image | MediaBadge::Sticker => Icon::Image,
        MediaBadge::Video => Icon::Video,
        MediaBadge::Audio => Icon::Audio,
        MediaBadge::VoiceNote => Icon::Mic,
        MediaBadge::Document => Icon::Document,
        MediaBadge::Poll => Icon::Poll,
        MediaBadge::Location | MediaBadge::Contact => Icon::Info,
        MediaBadge::Deleted => Icon::Block,
    }
}

fn waveform_samples(raw: &[u8], seed_key: &str) -> Vec<u8> {
    if !raw.is_empty() {
        return (0..WAVEFORM_BAR_COUNT)
            .map(|i| {
                let idx = (i * raw.len()) / WAVEFORM_BAR_COUNT;
                raw[idx].min(100)
            })
            .collect();
    }

    let mut hash: u32 = 2_166_136_261;
    for byte in seed_key.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }

    (0..WAVEFORM_BAR_COUNT)
        .map(|i| {
            let mixed = hash.wrapping_add((i as u32).wrapping_mul(265_443_576));
            let val = ((mixed ^ (mixed >> 13)) % 82) as u8;
            16 + val
        })
        .collect()
}

fn document_extension(file_name: &str, mime_type: &str) -> String {
    if let Some((_, ext)) = file_name.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 5
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return ext.to_ascii_uppercase();
    }
    if let Some((_, sub)) = mime_type.split_once('/') {
        let cleaned = sub.split(';').next().unwrap_or(sub).trim();
        if !cleaned.is_empty() && cleaned.len() <= 5 {
            return cleaned.to_ascii_uppercase();
        }
    }
    "DOC".to_string()
}

fn document_badge_color(ext: &str, p: &theme::WaPalette) -> Color {
    match ext {
        "PDF" => Color::from_rgb(0.86, 0.19, 0.24),
        "DOC" | "DOCX" | "TXT" | "MD" => Color::from_rgb(0.16, 0.45, 0.85),
        "XLS" | "XLSX" | "CSV" => p.accent_alt,
        "ZIP" | "TAR" | "GZ" | "7Z" => Color::from_rgb(0.67, 0.45, 0.16),
        _ => Color::from_rgb(0.36, 0.40, 0.44),
    }
}

fn initials(name: &str) -> String {
    let mut chars = Vec::with_capacity(2);
    for word in name.split_whitespace() {
        if let Some(ch) = word.chars().find(|c| c.is_alphanumeric()) {
            chars.push(ch);
            if chars.len() == 2 {
                break;
            }
        }
    }
    if chars.len() == 1
        && let Some(second) = name.chars().filter(|c| c.is_alphanumeric()).nth(1)
    {
        chars.push(second);
    }
    if chars.is_empty() {
        "?".to_string()
    } else {
        chars
            .into_iter()
            .flat_map(char::to_uppercase)
            .take(2)
            .collect()
    }
}

fn truncate_preview(input: &str, max_chars: usize) -> String {
    let single_line = input.replace(['\n', '\r'], " ");
    let mut chars = single_line.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}...")
    } else {
        collected
    }
}

fn format_hh_mm(ts_secs: i64) -> String {
    let secs_in_day = ts_secs.rem_euclid(86_400);
    let hours = secs_in_day / 3600;
    let minutes = (secs_in_day % 3600) / 60;
    format!("{hours:02}:{minutes:02}")
}

fn format_duration(total_secs: u32) -> String {
    if total_secs >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            total_secs / 3600,
            (total_secs % 3600) / 60,
            total_secs % 60
        )
    } else {
        format!("{}:{:02}", total_secs / 60, total_secs % 60)
    }
}

fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        if b < 10.0 * KB {
            format!("{:.1} KB", b / KB)
        } else {
            format!("{:.0} KB", b / KB)
        }
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

const fn month_short_name(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

const fn weekday_name(day_since_epoch: i64) -> &'static str {
    match (day_since_epoch + 4).rem_euclid(7) {
        0 => "Sunday",
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        _ => "Saturday",
    }
}

fn format_date_separator(ts_secs: i64, now_secs: i64) -> String {
    let day = ts_secs.div_euclid(86_400);
    let today = now_secs.div_euclid(86_400);
    let diff = today - day;
    if diff == 0 {
        return "Today".to_string();
    }
    if diff == 1 {
        return "Yesterday".to_string();
    }
    if (2..=6).contains(&diff) {
        return weekday_name(day).to_string();
    }
    let (year, month, dom) = civil_from_days(day);
    let (now_year, _, _) = civil_from_days(today);
    if year == now_year {
        format!("{} {dom}", month_short_name(month))
    } else {
        format!("{} {dom}, {year}", month_short_name(month))
    }
}

fn format_last_seen(ts_secs: i64, now_secs: i64) -> String {
    let day = ts_secs.div_euclid(86_400);
    let today = now_secs.div_euclid(86_400);
    let time = format_hh_mm(ts_secs);
    match today - day {
        0 => format!("last seen today at {time}"),
        1 => format!("last seen yesterday at {time}"),
        _ => {
            let (_, month, dom) = civil_from_days(day);
            format!("last seen {} {dom} at {time}", month_short_name(month))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppConfig, ChatId, DemoMode};
    use std::path::PathBuf;
    use std::sync::Arc;

    fn sample_state() -> AppState {
        let (mut state, _) = AppState::boot(AppConfig {
            data_dir: PathBuf::from("/tmp/wa-test-data"),
            cache_dir: PathBuf::from("/tmp/wa-test-cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        });
        let chat_id = ChatId::new("15550148821@s.whatsapp.net");
        state.chats.push(ChatSummary {
            id: chat_id.clone(),
            title: Arc::from("Elena Lin"),
            is_group: false,
            is_archived: false,
            is_pinned: true,
            is_muted: false,
            mute_until_ts: None,
            is_favorite: false,
            is_locked: false,
            unread_count: 0,
            last_message_preview: "Hello!".to_string(),
            last_message_ts: 1_770_000_000,
            last_message_from_me: true,
            last_message_receipt: Some(ReceiptStatus::Read),
            last_message_media_tag: None,
            presence: PresenceState::Online,
            avatar_path: None,
            avatar_id: None,
        });
        state.active_chat_id = Some(chat_id);
        state
    }

    #[test]
    fn date_and_time_formatters_handle_relative_and_calendar_dates() {
        let now = 20_500 * 86_400 + 10 * 3600 + 42 * 60;
        assert_eq!(format_hh_mm(now), "10:42");
        assert_eq!(format_date_separator(now, now), "Today");
        assert_eq!(format_date_separator(now - 86_400, now), "Yesterday");
        assert_eq!(format_date_separator(0, now), "Jan 1, 1970");
        assert_eq!(format_last_seen(now, now), "last seen today at 10:42");
        assert_eq!(
            format_last_seen(now - 86_400, now),
            "last seen yesterday at 10:42"
        );
    }

    #[test]
    fn size_duration_and_initials_helpers_format_cleanly() {
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(2_048), "2.0 KB");
        assert_eq!(format_file_size(438_272), "428 KB");
        assert_eq!(format_file_size(3_145_728), "3.0 MB");
        assert_eq!(format_duration(18), "0:18");
        assert_eq!(format_duration(3_665), "1:01:05");
        assert_eq!(initials("Elena Lin"), "EL");
        assert_eq!(initials("Rust"), "RU");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn view_builds_empty_and_active_conversation_trees() {
        let mut state = sample_state();
        state.active_chat_id = None;
        drop(view(&state));
        state.theme_mode = ThemeMode::Light;
        drop(view(&state));

        state.theme_mode = ThemeMode::Dark;
        state.active_chat_id = Some(ChatId::new("15550148821@s.whatsapp.net"));
        state.has_more_local_messages = true;
        state.emoji_picker_open = true;
        state.composer_mode = ComposerMode::Editing {
            message_id: Arc::from("m1"),
            original_text: "original".to_string(),
        };
        state.messages.push(UiMessage {
            id: Arc::from("m1"),
            chat_id: ChatId::new("15550148821@s.whatsapp.net"),
            sender_jid: Arc::from("15550148821@s.whatsapp.net"),
            sender_name: Arc::from("Elena Lin"),
            sender_color_idx: 1,
            from_me: false,
            timestamp: 1_770_000_000,
            content: MessageContent::Text("Hey there!".to_string()),
            receipt: ReceiptStatus::Read,
            is_edited: true,
            is_starred: true,
            is_forwarded: true,
            quoted: None,
            reactions: vec![crate::model::ReactionSummary {
                emoji: "🔥".to_string(),
                count: 2,
                from_me: true,
            }],
        });
        let _active = view(&state);
    }
}
