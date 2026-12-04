pub mod chat_list;
pub mod conversation;
pub mod info_drawer;
pub mod nav_rail;
pub mod pairing;
pub mod secondary;
pub mod settings;

use crate::model::{AuthState, MessageContent, NavTab, RightDrawerMode, StatusItem, ThemeMode};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, radius, spacing, styles, typography};
use iced::alignment::{Horizontal, Vertical};
use iced::border;
use iced::font::{self, Font};
use iced::widget::{button, column, container, opaque, row, space, stack, text};
use iced::{Alignment, Background, Color, Element, Length, Padding};

pub(super) const FONT_MEDIUM: Font = Font {
    weight: font::Weight::Medium,
    ..Font::DEFAULT
};

pub(super) const FONT_SEMIBOLD: Font = Font {
    weight: font::Weight::Semibold,
    ..Font::DEFAULT
};

pub(super) const FONT_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellBreakpoint {
    Wide,
    Medium,
    Compact,
    Narrow,
}

pub fn breakpoint_for_width(width: f32) -> ShellBreakpoint {
    if width >= layout::BREAKPOINT_WIDE {
        ShellBreakpoint::Wide
    } else if width > layout::BREAKPOINT_COMPACT {
        ShellBreakpoint::Medium
    } else if width > layout::BREAKPOINT_NARROW {
        ShellBreakpoint::Compact
    } else {
        ShellBreakpoint::Narrow
    }
}

pub fn root(state: &AppState) -> Element<'_, Message> {
    let base: Element<'_, Message> = match state.auth {
        AuthState::Connected { .. } => authenticated_shell(state),
        AuthState::Initializing
        | AuthState::NeedsPairing { .. }
        | AuthState::Connecting
        | AuthState::Syncing { .. }
        | AuthState::Disconnected { .. }
        | AuthState::LoggedOut { .. } => pairing::view(state),
    };

    let has_status_modal = matches!(state.auth, AuthState::Connected { .. })
        && state.active_status_id.is_some()
        && active_status(state).is_some();
    let has_lightbox =
        matches!(state.auth, AuthState::Connected { .. }) && state.lightbox_image.is_some();
    let has_toast = state.toast_error.is_some();

    if !has_status_modal && !has_lightbox && !has_toast {
        return base;
    }

    let mut layers: Vec<Element<'_, Message>> = vec![base];

    if has_status_modal && let Some(status) = active_status(state) {
        layers.push(status_viewer_modal(state.theme_mode, status));
    }

    if has_lightbox && let Some(path) = state.lightbox_image.as_ref() {
        layers.push(lightbox_overlay(state.theme_mode, path));
    }

    if let Some(error_msg) = state.toast_error.as_deref() {
        layers.push(toast_overlay(state.theme_mode, error_msg));
    }

    stack(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn authenticated_shell(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let bp = breakpoint_for_width(state.window_width);
    let drawer_open = state.right_drawer != RightDrawerMode::Closed;

    match bp {
        ShellBreakpoint::Wide => {
            let mut cols: Vec<Element<'_, Message>> = vec![
                nav_rail::view(state, false),
                vertical_divider(mode),
                left_panel(state, Length::Fixed(layout::CHAT_LIST_DEFAULT_WIDTH)),
                vertical_divider(mode),
                container(conversation::view(state))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
            ];
            if drawer_open {
                cols.push(vertical_divider(mode));
                cols.push(
                    container(info_drawer::view(state))
                        .width(Length::Fixed(layout::INFO_DRAWER_WIDTH))
                        .height(Length::Fill)
                        .into(),
                );
            }
            container(row(cols).width(Length::Fill).height(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .style(styles::surface_panel(mode))
                .into()
        }
        ShellBreakpoint::Medium | ShellBreakpoint::Compact => {
            let left_width = if bp == ShellBreakpoint::Medium {
                layout::CHAT_LIST_DEFAULT_WIDTH
            } else {
                layout::CHAT_LIST_MIN_WIDTH
            };
            let base = container(
                row![
                    nav_rail::view(state, false),
                    vertical_divider(mode),
                    left_panel(state, Length::Fixed(left_width)),
                    vertical_divider(mode),
                    container(conversation::view(state))
                        .width(Length::Fill)
                        .height(Length::Fill),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::surface_panel(mode));

            if drawer_open {
                overlay_right_drawer(mode, base.into(), info_drawer::view(state))
            } else {
                base.into()
            }
        }
        ShellBreakpoint::Narrow => {
            let show_conversation = matches!(state.nav_tab, NavTab::Chats | NavTab::Archived)
                && state.active_chat_id.is_some();
            let active_pane: Element<'_, Message> = if show_conversation {
                container(conversation::view(state))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            } else {
                left_panel(state, Length::Fill)
            };

            let base = container(
                row![
                    nav_rail::view(state, true),
                    vertical_divider(mode),
                    active_pane,
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::surface_panel(mode));

            if show_conversation && drawer_open {
                overlay_right_drawer(mode, base.into(), info_drawer::view(state))
            } else {
                base.into()
            }
        }
    }
}

fn left_panel(state: &AppState, width: Length) -> Element<'_, Message> {
    let content = match state.nav_tab {
        NavTab::Chats | NavTab::Archived => chat_list::view(state),
        NavTab::Status | NavTab::Channels | NavTab::Communities | NavTab::Starred => {
            secondary::view(state)
        }
        NavTab::Settings => settings::view(state),
    };
    container(content)
        .width(width)
        .height(Length::Fill)
        .style(styles::surface_panel(state.theme_mode))
        .into()
}

fn overlay_right_drawer<'a>(
    mode: ThemeMode,
    base: Element<'a, Message>,
    drawer: Element<'a, Message>,
) -> Element<'a, Message> {
    let scrim = button(
        container(space())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::modal_scrim(mode)),
    )
    .padding(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(|_theme, _status| button::Style {
        background: None,
        ..Default::default()
    })
    .on_press(Message::ToggleRightDrawer(RightDrawerMode::Closed));

    let drawer_sheet = row![
        space::horizontal(),
        opaque(
            row![
                vertical_divider(mode),
                container(drawer)
                    .width(Length::Fixed(layout::INFO_DRAWER_WIDTH))
                    .height(Length::Fill)
                    .style(styles::surface_panel(mode)),
            ]
            .height(Length::Fill)
        ),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    stack![base, scrim, drawer_sheet]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn active_status(state: &AppState) -> Option<&StatusItem> {
    let id = state.active_status_id.as_ref()?;
    state.statuses.iter().find(|s| &s.id == id)
}

fn status_viewer_modal<'a>(mode: ThemeMode, status: &'a StatusItem) -> Element<'a, Message> {
    let p = palette(mode);
    let now_ts = wacore::time::now_secs();
    let bg_color = Color::from_rgb(
        ((status.bg_color_hex >> 16) & 0xFF) as f32 / 255.0,
        ((status.bg_color_hex >> 8) & 0xFF) as f32 / 255.0,
        (status.bg_color_hex & 0xFF) as f32 / 255.0,
    );

    let header = row![
        avatar_badge(
            mode,
            &status.author_name,
            status.avatar_color_idx,
            layout::AVATAR_HEADER,
            14.0,
        ),
        column![
            text(status.author_name.as_ref())
                .size(typography::SECTION_TITLE)
                .font(FONT_SEMIBOLD)
                .color(Color::WHITE),
            text(format_chat_timestamp(status.timestamp, now_ts))
                .size(typography::CHAT_TIME)
                .color(Color::from_rgba(1.0, 1.0, 1.0, 0.78)),
        ]
        .spacing(spacing::XXS),
        space::horizontal(),
        button(icon(Icon::Close, 20.0, Color::WHITE))
            .padding(spacing::SM)
            .style(styles::icon_button(mode))
            .on_press(Message::CloseStatusViewer),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let card = container(
        column![
            header,
            container(
                text(&status.text_preview)
                    .size(22.0)
                    .font(FONT_MEDIUM)
                    .color(Color::WHITE)
                    .align_x(Horizontal::Center)
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .padding(spacing::XXL),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fixed(420.0))
    .height(Length::Fixed(520.0))
    .padding(spacing::LG)
    .style(move |_theme| container::Style {
        background: Some(Background::Color(bg_color)),
        text_color: Some(Color::WHITE),
        border: border::Border {
            color: p.border_divider,
            width: 1.0,
            radius: radius::CARD.into(),
        },
        ..Default::default()
    });

    opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(styles::modal_scrim(mode)),
    )
}

fn lightbox_overlay<'a>(mode: ThemeMode, path: &'a std::path::Path) -> Element<'a, Message> {
    let p = palette(mode);
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Media preview");

    let card = container(
        column![
            row![
                icon(Icon::Image, 18.0, p.text_secondary),
                text(label)
                    .size(typography::SECTION_TITLE)
                    .font(FONT_SEMIBOLD)
                    .color(p.text_primary),
                space::horizontal(),
                button(icon(Icon::Close, 18.0, p.text_secondary))
                    .padding(spacing::SM)
                    .style(styles::icon_button(mode))
                    .on_press(Message::CloseLightbox),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            horizontal_divider(mode),
            container(
                column![
                    icon(Icon::Image, 48.0, p.text_muted),
                    text(path.display().to_string())
                        .size(typography::CHAT_TIME)
                        .color(p.text_secondary),
                ]
                .spacing(spacing::SM)
                .align_x(Alignment::Center)
            )
            .width(Length::Fill)
            .height(Length::Fixed(320.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        ]
        .spacing(spacing::MD),
    )
    .width(Length::Fixed(520.0))
    .padding(spacing::LG)
    .style(styles::context_menu(mode));

    opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(styles::modal_scrim(mode)),
    )
}

fn toast_overlay<'a>(mode: ThemeMode, message: &'a str) -> Element<'a, Message> {
    let p = palette(mode);
    let banner = opaque(
        container(
            row![
                text(message)
                    .size(typography::CHAT_PREVIEW)
                    .color(p.danger)
                    .width(Length::Shrink),
                button(icon(Icon::Close, 14.0, p.danger))
                    .padding(spacing::XS)
                    .style(styles::danger_row_button(mode))
                    .on_press(Message::DismissToast),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .style(styles::toast_error(mode)),
    );

    container(banner)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(spacing::XL)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Bottom)
        .into()
}

pub(super) fn vertical_divider<'a>(mode: ThemeMode) -> Element<'a, Message> {
    container(space())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(styles::divider(mode))
        .into()
}

pub(super) fn horizontal_divider<'a>(mode: ThemeMode) -> Element<'a, Message> {
    container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(styles::divider(mode))
        .into()
}

pub(super) fn avatar_badge<'a>(
    mode: ThemeMode,
    label: &str,
    color_idx: usize,
    size: f32,
    font_size: f32,
) -> Element<'a, Message> {
    let (_, fg) = crate::theme::avatar_colors(mode, color_idx);
    container(
        text(initials(label))
            .size(font_size)
            .font(FONT_SEMIBOLD)
            .color(fg),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .center_x(Length::Fixed(size))
    .center_y(Length::Fixed(size))
    .style(styles::avatar_circle(mode, color_idx))
    .into()
}

pub(super) fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter(|w| !w.is_empty());
    match (words.next(), words.next()) {
        (Some(first), Some(second)) => {
            let mut out = String::with_capacity(4);
            if let Some(c) = first.chars().next() {
                for up in c.to_uppercase() {
                    out.push(up);
                }
            }
            if let Some(c) = second.chars().next() {
                for up in c.to_uppercase() {
                    out.push(up);
                }
            }
            out
        }
        (Some(first), None) => first.chars().take(2).flat_map(char::to_uppercase).collect(),
        _ => "?".to_string(),
    }
}

pub(super) fn truncate_single_line(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub(super) fn message_preview_text(content: &MessageContent) -> String {
    match content {
        MessageContent::Text(body) => body.clone(),
        MessageContent::Media {
            attachment,
            caption,
        } => {
            if let Some(cap) = caption.as_deref()
                && !cap.trim().is_empty()
            {
                return cap.to_string();
            }
            if let Some(name) = attachment.file_name.as_deref()
                && !name.trim().is_empty()
            {
                return name.to_string();
            }
            match attachment.kind {
                crate::model::MediaKind::Image => "Photo".to_string(),
                crate::model::MediaKind::Video => "Video".to_string(),
                crate::model::MediaKind::Audio => "Audio".to_string(),
                crate::model::MediaKind::VoiceNote => "Voice message".to_string(),
                crate::model::MediaKind::Document => "Document".to_string(),
                crate::model::MediaKind::Sticker => "Sticker".to_string(),
            }
        }
        MessageContent::Poll { question, .. } => format!("Poll: {question}"),
        MessageContent::System(note) => note.clone(),
        MessageContent::Revoked => "This message was deleted".to_string(),
        MessageContent::Unsupported(label) => label.clone(),
    }
}

pub(super) fn format_chat_timestamp(ts: i64, now_ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let day = ts.div_euclid(86_400);
    let now_day = now_ts.div_euclid(86_400);
    let diff = now_day - day;

    if diff == 0 {
        let secs_in_day = ts.rem_euclid(86_400);
        let hour = secs_in_day / 3_600;
        let minute = (secs_in_day % 3_600) / 60;
        format!("{hour:02}:{minute:02}")
    } else if diff == 1 {
        "Yesterday".to_string()
    } else if (2..=6).contains(&diff) {
        let weekday = (day + 4).rem_euclid(7);
        match weekday {
            0 => "Sunday",
            1 => "Monday",
            2 => "Tuesday",
            3 => "Wednesday",
            4 => "Thursday",
            5 => "Friday",
            _ => "Saturday",
        }
        .to_string()
    } else {
        let (year, month, day_of_month) = civil_from_days(day);
        format!("{day_of_month:02}/{month:02}/{year:04}")
    }
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

pub(super) fn format_compact_count(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_breakpoints_match_whatsapp_web_spec() {
        assert_eq!(breakpoint_for_width(1440.0), ShellBreakpoint::Wide);
        assert_eq!(breakpoint_for_width(1301.0), ShellBreakpoint::Wide);
        assert_eq!(breakpoint_for_width(1300.0), ShellBreakpoint::Medium);
        assert_eq!(breakpoint_for_width(901.0), ShellBreakpoint::Medium);
        assert_eq!(breakpoint_for_width(900.0), ShellBreakpoint::Compact);
        assert_eq!(breakpoint_for_width(749.0), ShellBreakpoint::Compact);
        assert_eq!(breakpoint_for_width(748.0), ShellBreakpoint::Narrow);
        assert_eq!(breakpoint_for_width(480.0), ShellBreakpoint::Narrow);
    }

    #[test]
    fn initials_extracts_clean_labels() {
        assert_eq!(initials("Elena Lin"), "EL");
        assert_eq!(initials("Rust Core Team"), "RC");
        assert_eq!(initials("Maya"), "MA");
        assert_eq!(initials("   "), "?");
    }

    #[test]
    fn timestamp_formatting_covers_today_yesterday_weekday_and_date() {
        let base_day = 20_000_i64 * 86_400;
        let now = base_day + 15 * 3_600 + 30 * 60;

        assert_eq!(
            format_chat_timestamp(base_day + 9 * 3_600 + 5 * 60, now),
            "09:05"
        );
        assert_eq!(format_chat_timestamp(base_day - 3_600, now), "Yesterday");
        assert_eq!(format_chat_timestamp(base_day - 3 * 86_400, now), "Tuesday");
        assert_eq!(format_chat_timestamp(1_704_067_200, now), "01/01/2024");
        assert_eq!(format_chat_timestamp(0, now), "");
    }

    #[test]
    fn compact_counts_format_thousands_and_millions() {
        assert_eq!(format_compact_count(850), "850");
        assert_eq!(format_compact_count(12_400), "12.4K");
        assert_eq!(format_compact_count(2_500_000), "2.5M");
    }

    #[test]
    fn root_renders_all_auth_tabs_breakpoints_and_themes_without_panic() {
        use crate::model::{
            AppConfig, ChannelSummary, ChatId, ChatSummary, CommunitySummary, DemoMode, MediaBadge,
            PairingTab, PresenceState, ReceiptStatus, StarredMessageItem, UiMessage,
        };
        use std::path::PathBuf;
        use std::sync::Arc;

        let config = AppConfig {
            data_dir: PathBuf::from("/tmp/wa-desktop-test"),
            cache_dir: PathBuf::from("/tmp/wa-desktop-cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        };
        let (mut state, _) = AppState::boot(config);

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            state.theme_mode = mode;

            state.auth = AuthState::NeedsPairing {
                qr_code: Some("2@test-qr-code-value".to_string()),
                qr_expires_in_secs: Some(45),
                qr_exhausted: false,
                pairing_code: None,
                pairing_code_expires_in_secs: None,
                phone_error: None,
                stay_logged_in: true,
            };
            state.pairing_tab = PairingTab::QrCode;
            let _ = root(&state);

            state.pairing_tab = PairingTab::PhoneNumber;
            state.phone_input = "5550101234".to_string();
            let _ = root(&state);

            state.auth = AuthState::NeedsPairing {
                qr_code: None,
                qr_expires_in_secs: None,
                qr_exhausted: true,
                pairing_code: Some("ABCD-1234".to_string()),
                pairing_code_expires_in_secs: Some(120),
                phone_error: None,
                stay_logged_in: false,
            };
            let _ = root(&state);

            state.auth = AuthState::Syncing {
                progress: 64,
                label: "Syncing recent messages".to_string(),
            };
            let _ = root(&state);

            state.auth = AuthState::Disconnected {
                reason: "Network offline".to_string(),
            };
            state.toast_error = Some("Temporary error".to_string());
            let _ = root(&state);
            state.toast_error = None;

            state.auth = AuthState::Connected {
                self_jid: Arc::from("15550100001@s.whatsapp.net"),
                self_name: "Alex Rivera".to_string(),
                self_about: "Building fast Rust apps".to_string(),
            };
            state.chats = vec![ChatSummary {
                id: ChatId::new("15550109999@s.whatsapp.net"),
                title: Arc::from("Elena Lin"),
                is_group: false,
                is_archived: false,
                is_pinned: true,
                is_muted: false,
                mute_until_ts: None,
                is_favorite: true,
                is_locked: false,
                unread_count: 2,
                last_message_preview: "Looks clean".to_string(),
                last_message_ts: 1_700_000_000,
                last_message_from_me: true,
                last_message_receipt: Some(ReceiptStatus::Read),
                last_message_media_tag: Some(MediaBadge::Document),
                presence: PresenceState::Online,
                avatar_path: None,
                avatar_id: None,
            }];
            state.active_chat_id = Some(ChatId::new("15550109999@s.whatsapp.net"));
            state.archived_count = 3;
            state.total_unread = 4;
            state.statuses = vec![StatusItem {
                id: Arc::from("st-1"),
                author_jid: Arc::from("15550109999@s.whatsapp.net"),
                author_name: Arc::from("Elena Lin"),
                timestamp: 1_700_000_000,
                text_preview: "Shipping the Rust desktop build!".to_string(),
                bg_color_hex: 0x103529,
                seen: false,
                avatar_color_idx: 1,
            }];
            state.channels = vec![ChannelSummary {
                id: ChatId::new("120363@newsletter"),
                name: Arc::from("Rust Weekly"),
                description: "Systems news".to_string(),
                subscribers: 48_200,
                verified: true,
                unread_count: 1,
                last_post_preview: "New release notes".to_string(),
                last_post_ts: 1_700_000_000,
                avatar_color_idx: 2,
            }];
            state.communities = vec![CommunitySummary {
                id: ChatId::new("120363001@g.us"),
                name: Arc::from("Rust Builders"),
                description: "Systems engineering groups".to_string(),
                subgroup_count: 1,
                subgroups: state.chats.clone(),
                avatar_color_idx: 3,
            }];
            state.starred_messages = vec![StarredMessageItem {
                chat_id: ChatId::new("15550109999@s.whatsapp.net"),
                chat_title: Arc::from("Elena Lin"),
                message: UiMessage {
                    id: Arc::from("m-1"),
                    chat_id: ChatId::new("15550109999@s.whatsapp.net"),
                    sender_jid: Arc::from("15550109999@s.whatsapp.net"),
                    sender_name: Arc::from("Elena Lin"),
                    sender_color_idx: 1,
                    from_me: false,
                    timestamp: 1_700_000_000,
                    content: MessageContent::Text("Idle RSS under 45 MiB".to_string()),
                    receipt: ReceiptStatus::Read,
                    is_edited: false,
                    is_starred: true,
                    is_forwarded: false,
                    quoted: None,
                    reactions: Vec::new(),
                },
            }];

            for width in [1440.0, 1120.0, 820.0, 620.0] {
                state.window_width = width;
                for drawer in [
                    RightDrawerMode::Closed,
                    RightDrawerMode::ChatInfo,
                    RightDrawerMode::SearchInChat,
                ] {
                    state.right_drawer = drawer;
                    for tab in [
                        NavTab::Chats,
                        NavTab::Status,
                        NavTab::Channels,
                        NavTab::Communities,
                        NavTab::Archived,
                        NavTab::Starred,
                        NavTab::Settings,
                    ] {
                        state.nav_tab = tab;
                        let _ = root(&state);
                    }
                }
            }

            state.active_status_id = Some(Arc::from("st-1"));
            state.lightbox_image = Some(PathBuf::from("/tmp/sample.png"));
            let _ = root(&state);
            state.active_status_id = None;
            state.lightbox_image = None;
        }
    }
}
