mod attach_preview;
mod message_menu;
mod poll;
mod selectable;
#[cfg(test)]
mod selection_tests;
mod timeline_cues;
mod upload_state;
mod voice;
#[cfg(test)]
mod voice_tests;

use super::avatar::{AvatarSubject, avatar};
use super::composer;
use super::geometry::{self, ShellBreakpoint};
use super::header_button;
use super::info_drawer::peer_line;
use super::menus;
use super::popover::{Anchor, popover};
use super::rich_text::{self, Segment, TextStyle};
use super::spinner;
use crate::model::{
    ChatSummary, MediaAttachment, MediaBadge, MediaDownloadState, MediaKind, MessageContent, Popup,
    PresenceState, QuotedMessage, ReceiptStatus, RightDrawerMode, ThemeMode, UiMessage,
};
use crate::state::playback::NotePlayback;
use crate::state::video::VideoAction;
use crate::state::{AppState, Message, TIMELINE_ID};
use crate::theme::{self, Icon, icon, layout, palette, radius, spacing, styles, typography};
use crate::timefmt;
use iced::border::{self, Border, Radius};
use iced::font::{self, Font};
use iced::widget::{
    button, column, container, image, rich_text as rich, row, scrollable, space, span, stack, text,
    tooltip,
};
use iced::{Alignment, Background, Color, ContentFit, Element, Length, Padding, Pixels};
use std::path::Path;

pub(super) use attach_preview::prompt as attach_preview_prompt;

const QUICK_REACTIONS: &[&str] = &["👍", "❤️", "😂", "😮", "😢", "🙏"];

const GROUP_AVATAR_SIZE: f32 = 28.0;
pub(crate) const JUMP_TO_BOTTOM_THRESHOLD: f32 = 300.0;
const JUMP_BUTTON_SIZE: f32 = 44.0;
const REACTION_PILL_HEIGHT: f32 = 24.0;
const DATE_PILL_PADDING: Padding = Padding {
    top: 5.0,
    right: 12.0,
    bottom: 6.0,
    left: 12.0,
};
const BUBBLE_PADDING: Padding = Padding {
    top: 6.0,
    right: 7.0,
    bottom: 8.0,
    left: 9.0,
};
const DOCUMENT_BUBBLE_PADDING: Padding = Padding {
    top: 3.0,
    right: 3.0,
    bottom: 5.0,
    left: 3.0,
};
const DOCUMENT_TEXT_INSET: f32 = 5.0;
const DOCUMENT_CARD_WIDTH: f32 = 330.0;
const DOCUMENT_CARD_PADDING: Padding = Padding {
    top: 13.0,
    right: 14.0,
    bottom: 13.0,
    left: 19.0,
};
const FILE_ICON_SIZE: f32 = 30.0;
const FILE_LABEL_SIZE: f32 = 8.0;
const QUOTE_ART_SIZE: f32 = 58.0;
const QUOTE_ART_ICON_SIZE: f32 = 30.0;
const QUOTE_CHAR_WIDTH: f32 = 6.4;
const QUOTE_CHROME_WIDTH: f32 = 28.0;
const QUOTE_BADGE_WIDTH: f32 = 18.0;
const QUOTE_MAX_WIDTH: f32 = 420.0;
const QUOTE_PREVIEW_CHARS: usize = 96;
const MESSAGE_CHAR_WIDTH: f32 = 9.0;
const INLINE_META_WIDTH: f32 = 84.0;
const INLINE_EDITED_META_WIDTH: f32 = 120.0;

fn fits_beside_time(body: &str, is_edited: bool, width: f32) -> bool {
    let meta_width = if is_edited {
        INLINE_EDITED_META_WIDTH
    } else {
        INLINE_META_WIDTH
    };
    !body.contains('\n')
        && rich_text::large_emoji_size(body).is_none()
        && body.chars().count() as f32 * MESSAGE_CHAR_WIDTH + meta_width <= width
}

/// Iced ignores `Fill` children when it sizes a shrinking column, so the quote cannot widen the bubble itself.
fn quote_min_width(quoted: &QuotedMessage, art: QuoteArt<'_>) -> f32 {
    let chars = quoted
        .sender_name
        .chars()
        .count()
        .max(quoted.preview.chars().take(QUOTE_PREVIEW_CHARS).count());
    let badge_width = if quoted.media_badge.is_some() {
        QUOTE_BADGE_WIDTH
    } else {
        0.0
    };
    let art_width = match art {
        QuoteArt::None => 0.0,
        QuoteArt::Contact | QuoteArt::Picture(_) => QUOTE_ART_SIZE,
    };
    (chars as f32 * QUOTE_CHAR_WIDTH + QUOTE_CHROME_WIDTH + badge_width + art_width)
        .min(QUOTE_MAX_WIDTH)
}

/// The square on the right of a reply quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuoteArt<'a> {
    None,
    Contact,
    Picture(&'a Path),
}

struct RowExtras<'a> {
    playback: NotePlayback<'a>,
    quote_art: QuoteArt<'a>,
    spinner_frame: u8,
}

/// A picture is only known while the quoted message is loaded and its media is on disk.
fn quote_art<'a>(messages: &'a [UiMessage], quoted: Option<&QuotedMessage>) -> QuoteArt<'a> {
    let Some(quoted) = quoted else {
        return QuoteArt::None;
    };
    if quoted.media_badge == Some(MediaBadge::Contact) {
        return QuoteArt::Contact;
    }
    messages
        .iter()
        .find(|message| message.id == quoted.message_id)
        .and_then(|message| match &message.content {
            MessageContent::Media { attachment, .. } => {
                attachment.thumb_path.as_deref().or_else(|| {
                    (attachment.kind == MediaKind::Image)
                        .then_some(attachment.local_path.as_deref())
                        .flatten()
                })
            }
            _ => None,
        })
        .map_or(QuoteArt::None, QuoteArt::Picture)
}

fn side_inset(inset: f32) -> Padding {
    Padding::ZERO.left(inset).right(inset)
}

const fn medium_font() -> Font {
    Font {
        weight: font::Weight::Medium,
        ..theme::UI_FONT
    }
}

const fn italic_font() -> Font {
    Font {
        style: font::Style::Italic,
        ..theme::UI_FONT
    }
}

pub fn view(state: &AppState) -> Element<'_, Message> {
    let Some(chat) = state.active_chat() else {
        return empty_state_view(state.theme_mode);
    };

    let mode = state.theme_mode;
    let pane: Element<'_, Message> = match state.active_attach_preview() {
        Some(preview) => attach_preview::view(mode, preview),
        None => {
            let body = column![message_timeline(state, chat), composer::view(state)]
                .width(Length::Fill)
                .height(Length::Fill);
            stack![theme::wallpaper::view(mode), body]
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    };

    column![chat_header(state, chat), horizontal_divider(mode), pane]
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
        text("WhatsApp")
            .size(26.0)
            .font(medium_font())
            .color(p.text_primary)
            .align_x(Alignment::Center),
        container(
            text("Send and receive messages from your computer. Select a chat to start.")
                .size(typography::CHAT_PREVIEW)
                .line_height(typography::LINE_HEIGHT_BODY)
                .color(p.text_secondary)
                .align_x(Alignment::Center),
        )
        .max_width(440.0),
    ]
    .push(super::empty_shortcuts::view(mode))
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
    let is_narrow = geometry::breakpoint_for_width(state.window_width) == ShellBreakpoint::Narrow;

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

    let avatar = avatar(
        mode,
        AvatarSubject::of_summary(chat),
        chat.avatar_path.as_deref(),
        layout::AVATAR_HEADER,
    );

    let (subtitle_text, subtitle_is_accent) = header_subtitle(state, chat, now_secs);
    let subtitle_color = if subtitle_is_accent {
        p.accent
    } else {
        p.text_secondary
    };

    let title_font = match mode {
        ThemeMode::Dark => medium_font(),
        ThemeMode::Light => theme::UI_FONT,
    };
    let mut title_row = row![
        text(chat.title.as_ref())
            .size(typography::CONV_HEADER_TITLE)
            .font(title_font)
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

    let actions = row![
        super::calls::call_button(mode, &chat.id).map(|call| call.map(Message::Calls)),
        header_icon_button(
            mode,
            Icon::Search,
            state.right_drawer == RightDrawerMode::SearchInChat,
            "Search messages",
            Message::ToggleRightDrawer(RightDrawerMode::SearchInChat),
        ),
        Element::from(popover(
            header_icon_button(
                mode,
                Icon::MoreVert,
                state.popup == Popup::ChatMenu,
                "Menu",
                Message::TogglePopup(Popup::ChatMenu),
            ),
            (state.popup == Popup::ChatMenu).then(|| {
                let saved = state.contact_saved(&chat.id);
                menus::menu_panel(mode, menus::header_entries(chat, saved))
            }),
            Anchor::BelowRight,
            menus::MENU_WIDTH,
        )),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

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
    let btn = header_button(kind, tint)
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
        PresenceState::Online if !chat.is_group => ("online".to_string(), false),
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
        PresenceState::LastSeen(ts) => (
            timefmt::last_seen(timefmt::wall_clock(*ts), timefmt::wall_clock(now_secs)),
            false,
        ),
        PresenceState::Online | PresenceState::Unknown => {
            if chat.is_group {
                if let Some(details) = &state.active_details
                    && details.chat_id == chat.id
                    && !details.participants.is_empty()
                {
                    let preview = format_participants_preview(&details.participants);
                    return (preview, false);
                }
                ("Click here for group info".to_string(), false)
            } else {
                let phone = state
                    .active_details
                    .as_ref()
                    .filter(|details| details.chat_id == chat.id)
                    .map_or("", |details| details.subtitle.as_str());
                let line = peer_line(chat, &chat.title, phone)
                    .unwrap_or_else(|| "Click here for contact info".to_string());
                (line, false)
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

fn message_timeline<'a>(state: &'a AppState, chat: &'a ChatSummary) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_secs = wacore::time::now_secs();
    let max_bubble_width = geometry::bubble_max_width(
        state.window_width,
        state.right_drawer != RightDrawerMode::Closed,
    );

    let mut feed = column![].width(Length::Fill);

    if state.loading_older_messages {
        feed = feed.push(
            container(spinner::spinner(mode, state.spinner_frame))
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding(Padding::from([spacing::SM, 0.0])),
        );
    } else if state.has_more_local_messages || state.can_ask_phone_for_older_messages() {
        let load_btn = button(
            text("Load older messages")
                .size(typography::DATE_PILL)
                .font(medium_font()),
        )
        .padding(Padding::from([6.0, 14.0]))
        .style(styles::secondary_pill_button(mode))
        .on_press(Message::LoadOlderMessages);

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

    let mut prev_day = None;
    let mut prev_sender: Option<(&str, bool)> = None;
    let mut above_divider = None;

    for msg in &state.messages {
        let msg_time = timefmt::wall_clock(msg.timestamp);
        let msg_day = msg_time.date();
        if prev_day != Some(msg_day) {
            let label = timefmt::date_separator(msg_time, timefmt::wall_clock(now_secs));
            let pill = container(
                text(label)
                    .size(typography::DATE_SEPARATOR)
                    .font(medium_font())
                    .color(p.text_secondary),
            )
            .padding(DATE_PILL_PADDING)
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

        if state
            .unread_divider
            .as_ref()
            .is_some_and(|divider| divider.first_unread == msg.id)
        {
            above_divider = Some(std::mem::replace(&mut feed, column![].width(Length::Fill)));
            prev_sender = None;
        }

        if let MessageContent::System(notice) = &msg.content {
            let pill = container(
                text(notice.as_str())
                    .size(typography::DATE_SEPARATOR)
                    .color(p.text_secondary)
                    .shaping(text::Shaping::Advanced)
                    .align_x(Alignment::Center),
            )
            .max_width(460.0)
            .padding(DATE_PILL_PADDING)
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

        let menu = state
            .selection
            .is_none()
            .then(|| state.popup == Popup::MessageMenu(msg.id.clone()));
        let row_widget = message_row(
            mode,
            chat.is_group,
            msg,
            is_first_in_group,
            max_bubble_width,
            menu,
            RowExtras {
                playback: state.note_playback(&msg.id),
                quote_art: quote_art(&state.messages, msg.quoted.as_ref()),
                spinner_frame: state.spinner_frame,
            },
        );
        let row_widget = match &state.selection {
            Some(selection) => selectable::selectable(
                mode,
                selection.contains(&msg.id),
                msg.id.clone(),
                row_widget,
            ),
            None => row_widget,
        };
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

    if state.is_peer_typing() {
        feed = feed.push(
            container(typing_bubble(mode, state.animation_frame))
                .padding(Padding::new(0.0).top(spacing::SM)),
        );
    }

    let content = timeline_cues::feed_around_divider(state, above_divider, feed);

    let scroll = scrollable(content)
        .id(TIMELINE_ID)
        .width(Length::Fill)
        .height(Length::Shrink)
        .direction(styles::thin_scrollbar())
        .anchor_bottom()
        .on_scroll(|viewport| Message::TimelineScrolled(viewport.absolute_offset().y))
        .style(styles::scrollbar(mode));

    with_jump_button(
        mode,
        container(scroll)
            .width(Length::Fill)
            .align_bottom(Length::Fill)
            .into(),
        state.scrolled_from_bottom > JUMP_TO_BOTTOM_THRESHOLD,
    )
}

/// The timeline is always the first stack layer: iced drops widget state, scroll position
/// included, when the widget at a tree position changes type.
fn with_jump_button<'a>(
    mode: ThemeMode,
    timeline: Element<'a, Message>,
    visible: bool,
) -> Element<'a, Message> {
    let p = palette(mode);
    let jump = visible.then(|| {
        let round = button(
            container(icon(
                Icon::ChevronDown,
                layout::HEADER_ICON,
                p.text_secondary,
            ))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
        )
        .width(Length::Fixed(JUMP_BUTTON_SIZE))
        .height(Length::Fixed(JUMP_BUTTON_SIZE))
        .padding(0)
        .style(styles::floating_round_button(mode))
        .on_press(Message::JumpToBottom);

        container(round)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .padding(Padding::ZERO.right(15.0).bottom(17.0))
    });

    stack![timeline]
        .push(jump)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn typing_bubble<'a>(mode: ThemeMode, frame: u8) -> Element<'a, Message> {
    let p = palette(mode);
    let active = usize::from(frame % 4);
    let dots = row((0..3).map(|index| {
        let alpha = if index == active { 0.95 } else { 0.4 };
        let color = Color {
            a: alpha,
            ..p.text_secondary
        };
        container(space().width(Length::Fixed(8.0)).height(Length::Fixed(8.0)))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(color)),
                border: border::rounded(radius::PILL),
                ..Default::default()
            })
            .into()
    }))
    .spacing(spacing::XS);

    row![
        bubble_tail(mode, false, true),
        container(dots)
            .padding(Padding::from([13.0, 14.0]))
            .style(styles::message_bubble(mode, false, true)),
    ]
    .into()
}

fn message_row<'a>(
    mode: ThemeMode,
    is_group: bool,
    msg: &'a UiMessage,
    is_first_in_group: bool,
    max_bubble_width: f32,
    menu: Option<bool>,
    extras: RowExtras<'a>,
) -> Element<'a, Message> {
    let bubble = message_bubble(
        mode,
        is_group,
        msg,
        is_first_in_group,
        max_bubble_width,
        extras,
    );
    let bubble = match menu {
        Some(open) if !matches!(msg.content, MessageContent::Revoked) => {
            message_menu::with_message_menu(mode, msg, bubble, open)
        }
        Some(_) | None => bubble,
    };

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

    let tail = bubble_tail(mode, msg.from_me, is_first_in_group);
    let tailed = if msg.from_me {
        row![stack_col, tail]
    } else if is_group {
        let sender: Element<'a, Message> = if is_first_in_group {
            avatar(mode, AvatarSubject::Person, None, GROUP_AVATAR_SIZE)
        } else {
            space().width(Length::Fixed(GROUP_AVATAR_SIZE)).into()
        };
        row![
            container(sender).padding(Padding::new(0.0).right(spacing::XS)),
            tail,
            stack_col
        ]
    } else {
        row![tail, stack_col]
    };

    container(tailed)
        .width(Length::Fill)
        .align_x(if msg.from_me {
            Alignment::End
        } else {
            Alignment::Start
        })
        .into()
}

fn bubble_tail<'a>(
    mode: ThemeMode,
    from_me: bool,
    is_first_in_group: bool,
) -> Element<'a, Message> {
    if !is_first_in_group {
        return space()
            .width(Length::Fixed(geometry::BUBBLE_TAIL_WIDTH))
            .into();
    }
    let p = palette(mode);
    let (shape, color) = if from_me {
        (Icon::BubbleTailOut, p.bubble_outgoing)
    } else {
        (Icon::BubbleTailIn, p.bubble_incoming)
    };
    icon(shape, geometry::BUBBLE_TAIL_WIDTH, color).into()
}

fn message_bubble<'a>(
    mode: ThemeMode,
    is_group: bool,
    msg: &'a UiMessage,
    is_first_in_group: bool,
    max_bubble_width: f32,
    extras: RowExtras<'a>,
) -> Element<'a, Message> {
    let RowExtras {
        playback,
        quote_art,
        spinner_frame,
    } = extras;
    let p = palette(mode);
    let mut sections: Vec<Element<'a, Message>> = Vec::new();
    let is_document = matches!(
        &msg.content,
        MessageContent::Media { attachment, .. } if attachment.kind == MediaKind::Document
    );
    let has_inset_card = is_document || msg.quoted.is_some();
    let (padding, inset) = if has_inset_card {
        (DOCUMENT_BUBBLE_PADDING, DOCUMENT_TEXT_INSET)
    } else {
        (BUBBLE_PADDING, 0.0)
    };

    if msg.is_forwarded {
        sections.push(
            container(
                row![
                    icon(Icon::Forward, 12.0, p.text_muted),
                    text("Forwarded")
                        .size(11.5)
                        .font(italic_font())
                        .color(p.text_muted),
                ]
                .spacing(spacing::XS)
                .align_y(Alignment::Center),
            )
            .padding(side_inset(inset))
            .into(),
        );
    }

    if is_group && !msg.from_me && is_first_in_group {
        sections.push(
            container(
                text(msg.sender_name.as_ref())
                    .size(typography::QUOTE_SENDER)
                    .font(medium_font())
                    .color(theme::sender_name_color(mode, msg.sender_color_idx))
                    .shaping(text::Shaping::Advanced),
            )
            .padding(side_inset(inset))
            .into(),
        );
    }

    if let Some(quoted) = &msg.quoted {
        sections.push(quoted_reply_box(mode, msg.from_me, quoted, quote_art));
    }

    let quote_width = msg.quoted.as_ref().map(|quoted| {
        let card_width =
            quote_min_width(quoted, quote_art).min(max_bubble_width - padding.left - padding.right);
        (card_width - 2.0 * inset).max(0.0)
    });
    let time_fills_quote_line = matches!(
        (&msg.content, quote_width),
        (MessageContent::Text(content), Some(width))
            if fits_beside_time(content, msg.is_edited, width)
    );

    if time_fills_quote_line {
        sections.push(
            container(
                row![
                    message_content_view(mode, msg, playback, spinner_frame),
                    space().width(Length::Fill),
                    metadata_row(mode, msg)
                ]
                .align_y(Alignment::End),
            )
            .padding(side_inset(inset))
            .into(),
        );
    } else if matches!(msg.content, MessageContent::Text(_)) {
        sections.push(
            container(
                row![
                    message_content_view(mode, msg, playback, spinner_frame),
                    metadata_row(mode, msg)
                ]
                .spacing(spacing::MD)
                .align_y(Alignment::End)
                .wrap()
                .vertical_spacing(spacing::XXS)
                .align_x(Alignment::End),
            )
            .padding(side_inset(inset))
            .into(),
        );
    } else {
        sections.push(message_content_view(mode, msg, playback, spinner_frame));
        sections.push(
            container(metadata_row(mode, msg))
                .width(Length::Fill)
                .align_x(Alignment::End)
                .padding(side_inset(inset))
                .into(),
        );
    }

    let mut body = column![];
    if let Some(quoted) = &msg.quoted {
        body = body.push(space().width(Length::Fixed(quote_min_width(quoted, quote_art))));
    }
    for (idx, section) in sections.into_iter().enumerate() {
        if idx > 0 {
            body = body.push(space().height(Length::Fixed(spacing::XS)));
        }
        body = body.push(section);
    }

    container(body)
        .width(Length::Shrink)
        .max_width(max_bubble_width)
        .padding(padding)
        .style(styles::message_bubble(mode, msg.from_me, is_first_in_group))
        .into()
}

fn formatted_text<'a>(mode: ThemeMode, body: &'a str) -> Element<'a, Message> {
    let p = palette(mode);
    if let Some(size) = rich_text::large_emoji_size(body) {
        return text(body)
            .size(size)
            .shaping(text::Shaping::Advanced)
            .into();
    }

    let spans: Vec<text::Span<'a, String, Font>> = rich_text::parse(body)
        .into_iter()
        .map(|segment| match segment {
            Segment::Text(content, style) => span(content)
                .font(segment_font(style))
                .strikethrough(style.strike),
            Segment::Link(url, style) => span(url)
                .font(segment_font(style))
                .color(p.accent)
                .underline(true)
                .link(rich_text::link_target(url)),
        })
        .collect();

    rich(spans)
        .on_link_click(Message::OpenLink)
        .size(typography::MESSAGE_BODY)
        .line_height(Pixels(typography::MESSAGE_LINE_HEIGHT))
        .color(p.text_primary)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

fn segment_font(style: TextStyle) -> Font {
    let base = if style.mono {
        Font::MONOSPACE
    } else {
        theme::UI_FONT
    };
    Font {
        weight: if style.bold {
            font::Weight::Bold
        } else {
            base.weight
        },
        style: if style.italic {
            font::Style::Italic
        } else {
            base.style
        },
        ..base
    }
}

fn quoted_reply_box<'a>(
    mode: ThemeMode,
    from_me: bool,
    quoted: &'a QuotedMessage,
    art: QuoteArt<'a>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let bar = container(space())
        .width(Length::Fixed(layout::QUOTE_BAR_WIDTH))
        .height(Length::Fill)
        .style(styles::quoted_reply_bar(mode, quoted.sender_color_idx));

    let mut preview_row = row![].spacing(spacing::XS).align_y(Alignment::Center);
    if let Some(badge) = quoted.media_badge {
        preview_row = preview_row.push(icon(media_badge_icon(badge), 14.0, p.text_secondary));
    }
    preview_row = preview_row.push(
        text(truncate_preview(&quoted.preview, QUOTE_PREVIEW_CHARS))
            .size(typography::QUOTE_BODY)
            .color(p.text_secondary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
    );

    let text_col = column![
        text(quoted.sender_name.as_ref())
            .size(typography::QUOTE_SENDER)
            .font(medium_font())
            .color(theme::quote_bar_color(mode, quoted.sender_color_idx))
            .shaping(text::Shaping::Advanced),
        preview_row,
    ]
    .spacing(3.0)
    .width(Length::Fill)
    .padding(Padding {
        top: 6.0,
        right: 10.0,
        bottom: 6.0,
        left: 8.0,
    });

    let right_radius = Radius {
        top_left: 0.0,
        top_right: radius::QUOTE,
        bottom_right: radius::QUOTE,
        bottom_left: 0.0,
    };

    let picture: Option<Element<'a, Message>> = match art {
        QuoteArt::None => None,
        QuoteArt::Picture(path) => Some(
            image(path)
                .width(Length::Fixed(QUOTE_ART_SIZE))
                .height(Length::Fixed(QUOTE_ART_SIZE))
                .content_fit(ContentFit::Cover)
                .border_radius(right_radius)
                .into(),
        ),
        QuoteArt::Contact => Some(
            container(icon(
                Icon::PersonSilhouette,
                QUOTE_ART_ICON_SIZE,
                p.text_secondary,
            ))
            .center_x(Length::Fixed(QUOTE_ART_SIZE))
            .center_y(Length::Fixed(QUOTE_ART_SIZE))
            .style(styles::quoted_contact_tile(mode))
            .into(),
        ),
    };

    container(
        row![bar, text_col, picture]
            .height(Length::Shrink)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .style(styles::quoted_reply_box(mode, from_me))
    .into()
}

fn message_content_view<'a>(
    mode: ThemeMode,
    msg: &'a UiMessage,
    playback: NotePlayback<'a>,
    spinner_frame: u8,
) -> Element<'a, Message> {
    let p = palette(mode);
    match &msg.content {
        MessageContent::Text(body) => formatted_text(mode, body),
        MessageContent::Media {
            attachment,
            caption,
        } => media_content_view(
            mode,
            msg,
            attachment,
            caption.as_deref(),
            (playback, spinner_frame),
        ),
        MessageContent::Poll { .. } => poll::view(mode, msg).unwrap_or_else(|| space().into()),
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
        MessageContent::Withheld(reason) => row![
            icon(
                reason.badge().map_or(Icon::Clock, media_badge_icon),
                14.0,
                p.text_muted
            ),
            text(reason.label())
                .size(typography::MESSAGE_BODY)
                .font(italic_font())
                .color(p.text_muted)
                .width(Length::Fill),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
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
    (playback, spinner_frame): (NotePlayback<'a>, u8),
) -> Element<'a, Message> {
    let p = palette(mode);
    let card: Element<'a, Message> = match attachment.kind {
        MediaKind::Image | MediaKind::Sticker => image_media_card(mode, msg, attachment),
        MediaKind::Video => video_media_card(mode, msg, attachment),
        MediaKind::VoiceNote | MediaKind::Audio => {
            voice::voice_audio_card(mode, msg, attachment, playback)
        }
        MediaKind::Document => document_media_card(mode, msg, attachment),
    };
    let card = upload_state::over_card(msg, attachment.kind, spinner_frame, card);

    let Some(cap) = caption.filter(|c| !c.trim().is_empty()) else {
        return card;
    };

    let inset = if attachment.kind == MediaKind::Document {
        DOCUMENT_TEXT_INSET
    } else {
        0.0
    };
    column![
        card,
        container(
            text(cap)
                .size(typography::MESSAGE_BODY)
                .line_height(Pixels(typography::MESSAGE_LINE_HEIGHT))
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::WordOrGlyph)
        )
        .padding(side_inset(inset)),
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
            .font(medium_font())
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

    let open = Message::Video(VideoAction::Open(msg.id.clone()));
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
            .on_press(open)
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

    let card = container(content)
        .width(Length::Fixed(268.0))
        .height(Length::Fixed(158.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(spacing::MD)
        .style(styles::media_card(mode, msg.from_me));
    button(card)
        .padding(0)
        .style(styles::menu_item_button(mode))
        .on_press(open)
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
    let badge = file_badge(p, &ext, FILE_ICON_SIZE);

    let subtitle = match attachment.file_size_bytes {
        Some(bytes) => format!("{ext} • {}", format_file_size(bytes)),
        None => ext.clone(),
    };

    let info_col = column![
        text(file_name)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_primary)
            .shaping(text::Shaping::Advanced)
            .wrapping(text::Wrapping::WordOrGlyph),
        text(subtitle)
            .size(typography::BUBBLE_TIME)
            .color(p.text_secondary),
    ]
    .spacing(spacing::XXS)
    .width(Length::Fill);

    let trailing: Option<Element<'a, Message>> = match &attachment.download_state {
        MediaDownloadState::Ready => None,
        MediaDownloadState::Downloading => Some(
            container(icon(Icon::Clock, 16.0, p.text_secondary))
                .width(Length::Fixed(32.0))
                .height(Length::Fixed(32.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into(),
        ),
        MediaDownloadState::RemoteAvailable | MediaDownloadState::Failed(_) => Some(
            button(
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
        ),
    };

    container(
        row![badge, info_col, trailing]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(DOCUMENT_CARD_WIDTH))
    .padding(DOCUMENT_CARD_PADDING)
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
        MediaDownloadState::Ready => space().into(),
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
        text(timefmt::hour_minute(timefmt::wall_clock(msg.timestamp)))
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
        let emoji = text(reaction.emoji.as_str())
            .size(14.0)
            .font(theme::EMOJI_FONT)
            .shaping(text::Shaping::Advanced);
        let count = (reaction.count > 1).then(|| text(reaction.count.to_string()).size(14.0));
        let face = row![emoji, count]
            .spacing(spacing::XS)
            .align_y(Alignment::Center);
        let pill = button(container(face).center_y(Length::Fill))
            .height(Length::Fixed(REACTION_PILL_HEIGHT))
            .padding(Padding::from([0.0, spacing::XS + spacing::XXS]))
            .style(styles::reaction_pill(mode, reaction.from_me))
            .on_press(Message::SendReaction {
                message_id: msg.id.clone(),
                emoji: reaction.emoji.clone(),
            });
        pills = pills.push(pill);
    }
    pills.into()
}

const fn media_badge_icon(badge: MediaBadge) -> Icon {
    match badge {
        MediaBadge::Image | MediaBadge::Sticker => Icon::Image,
        MediaBadge::Video => Icon::Video,
        MediaBadge::Audio => Icon::Audio,
        MediaBadge::VoiceNote => Icon::Mic,
        MediaBadge::Document => Icon::Document,
        MediaBadge::Poll => Icon::Poll,
        MediaBadge::Contact => Icon::Person,
        MediaBadge::Location => Icon::Info,
        MediaBadge::Deleted => Icon::Block,
        MediaBadge::Passcode => Icon::Key,
    }
}

fn file_badge<'a>(p: &theme::WaPalette, ext: &str, size: f32) -> Element<'a, Message> {
    let scale = size / FILE_ICON_SIZE;
    let label: String = ext.chars().take(3).collect();
    stack![
        icon(Icon::FileShape, size, document_badge_color(ext, p)),
        container(
            text(label)
                .size(FILE_LABEL_SIZE * scale)
                .font(medium_font())
                .color(Color::WHITE),
        )
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .center_x(Length::Fixed(size))
        .align_bottom(Length::Fixed(size))
        .padding(Padding::ZERO.bottom(5.0 * scale)),
    ]
    .into()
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
        _ => p.text_secondary,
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

pub(super) fn format_duration(total_secs: u32) -> String {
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
            format!("{:.1} kB", b / KB)
        } else {
            format!("{:.0} kB", b / KB)
        }
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppConfig, ChatId, DemoMode};
    use iced::advanced::widget::Tree;
    use std::path::PathBuf;
    use std::sync::Arc;

    #[test]
    fn showing_the_jump_button_keeps_the_timeline_scroll_state() {
        let tree = |visible| {
            let timeline = scrollable(text("messages")).into();
            Tree::new(with_jump_button(ThemeMode::Dark, timeline, visible))
        };
        let (hidden, shown) = (tree(false), tree(true));

        // iced keeps a widget's state only while the tags down to it stay the same.
        assert_eq!(hidden.tag, shown.tag);
        assert_eq!(hidden.children[0].tag, shown.children[0].tag);
    }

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
            identity: Default::default(),
        });
        state.active_chat_id = Some(chat_id);
        state
    }

    #[test]
    fn a_short_chat_sits_just_above_the_composer() {
        let mut state = crate::views::test_support::demo_state("short_chat_bottom");
        let notice = "Maya turned off disappearing messages";
        state.messages.truncate(1);
        state.messages[0].content = MessageContent::System(notice.to_string());
        let composer = iced::widget::Id::new(crate::state::COMPOSER_ID);

        let mut gap = f32::MAX;
        crate::views::test_support::interact(&mut state, view, |ui| {
            let last = ui.find(notice).expect("last message").bounds();
            let input = ui.find(composer).expect("composer").bounds();
            gap = input.y - (last.y + last.height);
        });

        assert!((0.0..80.0).contains(&gap), "gap above composer was {gap}");
    }

    #[test]
    fn a_reply_quote_gets_the_picture_of_its_loaded_original() {
        let state = crate::views::test_support::demo_state("quote_art");
        let mut original = state.messages[0].clone();
        original.content = MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                kind: MediaKind::Image,
                mime_type: "image/jpeg".to_string(),
                file_name: None,
                file_size_bytes: None,
                duration_secs: None,
                width: None,
                height: None,
                waveform: Vec::new(),
                local_path: Some(PathBuf::from("photo.jpg")),
                thumb_path: None,
                download_state: MediaDownloadState::Ready,
                direct_path: None,
                media_key: None,
                file_sha256: None,
                file_enc_sha256: None,
            }),
            caption: None,
        };
        let quoted = |message_id: &Arc<str>, media_badge| QuotedMessage {
            message_id: Arc::clone(message_id),
            sender_name: Arc::from("Maya Lin"),
            sender_color_idx: 0,
            preview: "preview".to_string(),
            media_badge,
        };
        let loaded = [original];
        let id = Arc::clone(&loaded[0].id);
        let missing: Arc<str> = Arc::from("not-loaded");

        assert_eq!(
            quote_art(&loaded, Some(&quoted(&id, Some(MediaBadge::Image)))),
            QuoteArt::Picture(Path::new("photo.jpg"))
        );
        assert_eq!(
            quote_art(&loaded, Some(&quoted(&missing, Some(MediaBadge::Image)))),
            QuoteArt::None
        );
        assert_eq!(
            quote_art(&loaded, Some(&quoted(&missing, Some(MediaBadge::Contact)))),
            QuoteArt::Contact
        );
    }

    #[test]
    fn a_short_reply_keeps_its_time_on_the_message_line() {
        let mut state = crate::views::test_support::demo_state("quote_time");
        state.messages.truncate(1);
        state.messages[0].content = MessageContent::Text("ok".to_string());
        state.messages[0].is_edited = true;
        state.messages[0].quoted = Some(QuotedMessage {
            message_id: Arc::from("not-loaded"),
            sender_name: Arc::from("Maya Lin"),
            sender_color_idx: 0,
            preview: "The venue opens at nine".to_string(),
            media_badge: None,
        });

        crate::views::test_support::interact(&mut state, view, |ui| {
            let preview = ui
                .find("The venue opens at nine")
                .expect("quote preview")
                .bounds();
            let meta = ui.find("Edited").expect("metadata").bounds();
            let gap = meta.y - (preview.y + preview.height);
            assert!(
                gap < typography::MESSAGE_LINE_HEIGHT + spacing::XS,
                "time sits on its own line, {gap} below the quote"
            );
        });
    }

    #[test]
    fn a_short_reply_does_not_squeeze_its_quote() {
        let mut state = crate::views::test_support::demo_state("quote_width");
        state.messages.truncate(1);
        state.messages[0].content = MessageContent::Text("ok".to_string());
        state.messages[0].quoted = Some(QuotedMessage {
            message_id: Arc::from("not-loaded"),
            sender_name: Arc::from("Maya Lin"),
            sender_color_idx: 0,
            preview: "Jordan Vale".to_string(),
            media_badge: Some(MediaBadge::Contact),
        });

        crate::views::test_support::interact(&mut state, view, |ui| {
            let preview = ui.find("Jordan Vale").expect("quote preview").bounds();
            assert!(
                preview.height < 2.0 * typography::QUOTE_BODY,
                "preview wrapped to {preview:?}"
            );
        });
    }

    #[test]
    fn a_document_shows_its_type_then_its_size() {
        let mut state = crate::views::test_support::demo_state("document_meta");
        state.messages.truncate(1);
        state.messages[0].content = MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                kind: MediaKind::Document,
                mime_type: "image/jpeg".to_string(),
                file_name: Some("receipt.jpeg".to_string()),
                file_size_bytes: Some(96_256),
                duration_secs: None,
                width: None,
                height: None,
                waveform: Vec::new(),
                local_path: None,
                thumb_path: None,
                download_state: MediaDownloadState::Ready,
                direct_path: None,
                media_key: None,
                file_sha256: None,
                file_enc_sha256: None,
            }),
            caption: None,
        };

        crate::views::test_support::interact(&mut state, view, |ui| {
            ui.find("receipt.jpeg").expect("file name");
            ui.find("JPEG • 94 kB").expect("type and size");
            ui.find("JPE").expect("icon label");
        });
    }

    #[test]
    fn size_and_duration_helpers_format_cleanly() {
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(2_048), "2.0 kB");
        assert_eq!(format_file_size(438_272), "428 kB");
        assert_eq!(format_file_size(3_145_728), "3.0 MB");
        assert_eq!(format_duration(18), "0:18");
        assert_eq!(format_duration(3_665), "1:01:05");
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
        state.popup = Popup::EmojiPanel;
        state.scrolled_from_bottom = 600.0;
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
