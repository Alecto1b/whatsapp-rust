mod account_settings;
mod avatar;
pub mod calls;
mod channels;
pub mod chat_list;
mod composer;
pub mod conversation;
mod conversation_dialogs;
mod dialogs;
mod ellipsis;
mod emoji_panel;
mod empty_shortcuts;
pub mod geometry;
pub mod info_drawer;
mod media_panel;
mod menus;
pub mod nav_rail;
mod new_chat;
mod overlays;
pub mod pairing;
#[cfg(test)]
mod parity;
mod popover;
mod rich_text;
pub mod secondary;
pub mod settings;
mod status_compose;
#[cfg(test)]
mod test_support;

use crate::model::{AuthState, MessageContent, NavTab, RightDrawerMode, ThemeMode};
use crate::state::{AppState, Message};
use crate::theme::{Icon, UI_FONT, icon, layout, palette, spacing, styles, typography};
use crate::timefmt;
use geometry::{ShellBreakpoint, breakpoint_for_width};
use iced::font::{self, Font};
use iced::widget::{Button, button, column, container, opaque, row, space, stack, text};
use iced::{Alignment, Color, Element, Length};

pub(super) const FONT_MEDIUM: Font = Font {
    weight: font::Weight::Medium,
    ..UI_FONT
};

pub(super) const FONT_BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..UI_FONT
};

pub fn root(state: &AppState) -> Element<'_, Message> {
    let connected = matches!(state.auth, AuthState::Connected { .. });
    let base: Element<'_, Message> = if connected {
        authenticated_shell(state)
    } else {
        pairing::view(state)
    };
    let mode = state.theme_mode;

    let status = state
        .active_status_id
        .as_ref()
        .and_then(|id| state.statuses.iter().find(|status| &status.id == id));
    let modals = [
        status.map(|status| overlays::status_viewer(state, status)),
        state
            .lightbox_image
            .as_deref()
            .map(|path| overlays::lightbox(mode, path)),
        conversation_dialogs::view(state),
        dialogs::view(state),
        status_compose::view(state),
        state
            .confirm
            .as_ref()
            .map(|confirmation| overlays::confirm_dialog(state, confirmation)),
    ]
    .into_iter()
    .flatten()
    .filter(|_| connected);
    let toast = state
        .toast_error
        .as_deref()
        .map(|message| overlays::toast(mode, message));

    let call = calls::overlay(&state.calls, mode, &state.chats)
        .map(|card| card.map(Message::Calls))
        .filter(|_| connected);

    // The shell stays the first stack layer so opening a modal keeps its scroll positions.
    stack(std::iter::once(base).chain(modals).chain(call).chain(toast))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn main_pane(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let placeholder = match state.nav_tab {
        NavTab::Calls => Some((
            Icon::Phone,
            "Calls",
            "Start a voice call from a chat or from your call history.",
        )),
        NavTab::Status => Some((
            Icon::Status,
            "Status updates",
            "Click a contact to view their status updates.",
        )),
        NavTab::Channels => Some((
            Icon::Channels,
            "Channels",
            "Updates from the channels you follow appear in the list.",
        )),
        NavTab::Communities => Some((
            Icon::Communities,
            "Communities",
            "Groups that belong to your communities appear in the list.",
        )),
        NavTab::Settings => Some((Icon::Settings, "Settings", "")),
        NavTab::Chats | NavTab::Archived | NavTab::Starred | NavTab::NewChat | NavTab::Media => {
            None
        }
    };

    if state.nav_tab == NavTab::Channels
        && let Some(feed) = &state.library.channel_feed
    {
        return channels::feed(state, feed);
    }

    let Some((kind, title, body)) = placeholder else {
        return container(conversation::view(state))
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    };

    let p = palette(mode);
    container(
        column![
            icon(kind, 64.0, p.text_muted),
            text(title)
                .size(typography::PANEL_HEADER)
                .color(p.text_primary),
            text(body)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary),
        ]
        .spacing(spacing::MD)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .style(styles::surface_header(mode))
    .into()
}

fn authenticated_shell(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let bp = breakpoint_for_width(state.window_width);
    let drawer_open = state.right_drawer != RightDrawerMode::Closed;
    let list_width =
        geometry::chat_list_width(state.window_width).map_or(Length::Fill, Length::Fixed);

    match bp {
        ShellBreakpoint::Wide => {
            let drawer = drawer_open.then(|| {
                row![
                    vertical_divider(mode),
                    container(info_drawer::view(state))
                        .width(Length::Fixed(geometry::drawer(state.window_width).width()))
                        .height(Length::Fill),
                ]
            });
            container(
                row![
                    nav_rail::view(state, false),
                    vertical_divider(mode),
                    left_panel(state, list_width),
                    vertical_divider(mode),
                    main_pane(state),
                ]
                .push(drawer)
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::surface_panel(mode))
            .into()
        }
        ShellBreakpoint::Medium | ShellBreakpoint::Compact => {
            let base = container(
                row![
                    nav_rail::view(state, false),
                    vertical_divider(mode),
                    left_panel(state, list_width),
                    vertical_divider(mode),
                    main_pane(state),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(styles::surface_panel(mode));

            overlay_right_drawer(state, base.into(), drawer_open)
        }
        ShellBreakpoint::Narrow => {
            let show_conversation = match state.nav_tab {
                NavTab::Chats | NavTab::Archived => state.active_chat_id.is_some(),
                NavTab::Channels => state.library.channel_feed.is_some(),
                NavTab::Calls
                | NavTab::Status
                | NavTab::Communities
                | NavTab::Starred
                | NavTab::Settings
                | NavTab::NewChat
                | NavTab::Media => false,
            };
            let active_pane = if show_conversation {
                main_pane(state)
            } else {
                left_panel(state, list_width)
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

            overlay_right_drawer(state, base.into(), show_conversation && drawer_open)
        }
    }
}

fn left_panel(state: &AppState, width: Length) -> Element<'_, Message> {
    let content = match state.nav_tab {
        NavTab::Chats | NavTab::Archived => chat_list::view(state),
        NavTab::NewChat => new_chat::view(state),
        NavTab::Calls => {
            calls::history(&state.calls, state.theme_mode, &state.chats).map(Message::Calls)
        }
        NavTab::Status | NavTab::Communities | NavTab::Starred => secondary::view(state),
        NavTab::Channels => channels::panel(state),
        NavTab::Media => media_panel::pane(state),
        NavTab::Settings => settings::view(state),
    };
    container(content)
        .width(width)
        .height(Length::Fill)
        .style(styles::surface_panel(state.theme_mode))
        .into()
}

fn overlay_right_drawer<'a>(
    state: &'a AppState,
    base: Element<'a, Message>,
    open: bool,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let layers = open.then(|| {
        let scrim = button(
            container(space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(styles::modal_scrim(mode)),
        )
        .padding(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_theme, _status| button::Style::default())
        .on_press(Message::ToggleRightDrawer(RightDrawerMode::Closed));

        let sheet = row![
            space::horizontal(),
            opaque(
                row![
                    vertical_divider(mode),
                    container(info_drawer::view(state))
                        .width(Length::Fixed(geometry::drawer(state.window_width).width()))
                        .height(Length::Fill)
                        .style(styles::surface_panel(mode)),
                ]
                .height(Length::Fill)
            ),
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        [scrim.into(), sheet.into()]
    });

    stack(std::iter::once(base).chain(layers.into_iter().flatten()))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

pub(super) fn header_button<'a>(kind: Icon, tint: Color) -> Button<'a, Message> {
    button(
        container(icon(kind, layout::HEADER_ICON, tint))
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(layout::HEADER_BUTTON))
    .height(Length::Fixed(layout::HEADER_BUTTON))
    .padding(0)
}

pub(super) fn vertical_divider<'a>(mode: ThemeMode) -> Element<'a, Message> {
    container(space())
        .width(Length::Fixed(geometry::DIVIDER_WIDTH))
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

pub(super) fn single_line(raw: &str) -> String {
    raw.replace(['\n', '\r', '\t'], " ").trim().to_string()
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
            attachment.kind.label().to_string()
        }
        MessageContent::Poll { question, .. } => format!("Poll: {question}"),
        MessageContent::System(note) => note.clone(),
        MessageContent::Revoked => "This message was deleted".to_string(),
        MessageContent::Unsupported(label) => label.clone(),
        MessageContent::Withheld(reason) => reason.label().to_string(),
    }
}

pub(super) fn format_chat_timestamp(ts: i64, now_ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    timefmt::chat_list_label(timefmt::wall_clock(ts), timefmt::wall_clock(now_ts))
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
pub(crate) fn test_state(label: &str) -> (AppState, std::path::PathBuf) {
    use crate::model::{AppConfig, DemoMode};

    let dir = crate::backend::test_support::temp_dir(label);
    let (state, _) = AppState::boot(AppConfig {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
        demo_mode: DemoMode::DemoChats,
        initial_theme: ThemeMode::Dark,
        phone_pair: None,
    });
    (state, dir)
}

#[cfg(test)]
pub(crate) fn test_chat(id: &str, title: &str) -> crate::model::ChatSummary {
    crate::model::ChatSummary {
        id: crate::model::ChatId::from(id),
        title: std::sync::Arc::from(title),
        is_group: false,
        is_archived: false,
        is_pinned: false,
        is_muted: false,
        mute_until_ts: None,
        is_favorite: false,
        is_locked: false,
        unread_count: 0,
        last_message_preview: String::new(),
        last_message_ts: 0,
        last_message_from_me: false,
        last_message_receipt: None,
        last_message_media_tag: None,
        presence: crate::model::PresenceState::Unknown,
        avatar_path: None,
        avatar_id: None,
        identity: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChatId, Confirmation, Popup, SettingsPage, StatusItem};

    #[test]
    fn missing_timestamp_renders_no_label() {
        assert_eq!(format_chat_timestamp(0, 1_700_000_000), "");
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
            AppConfig, ChannelSummary, ChatSummary, CommunitySummary, DemoMode, MediaBadge,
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
                identity: Default::default(),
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
                    RightDrawerMode::Media,
                ] {
                    state.right_drawer = drawer;
                    for tab in [
                        NavTab::Chats,
                        NavTab::Calls,
                        NavTab::Status,
                        NavTab::Channels,
                        NavTab::Communities,
                        NavTab::Archived,
                        NavTab::Starred,
                        NavTab::Settings,
                        NavTab::NewChat,
                        NavTab::Media,
                    ] {
                        state.nav_tab = tab;
                        let _ = root(&state);
                    }
                }
            }

            let chat_id = ChatId::new("15550109999@s.whatsapp.net");
            state.active_status_id = Some(Arc::from("st-1"));
            state.lightbox_image = Some(PathBuf::from("/tmp/sample.png"));
            state.nav_tab = NavTab::Chats;
            for popup in [
                Popup::ListMenu,
                Popup::ChatMenu,
                Popup::AttachMenu,
                Popup::EmojiPanel,
                Popup::ChatRowMenu(chat_id.clone()),
            ] {
                state.popup = popup;
                let _ = root(&state);
            }
            for confirmation in [
                Confirmation::ClearChat(chat_id.clone()),
                Confirmation::DeleteChat(chat_id.clone()),
                Confirmation::BlockChat(chat_id.clone()),
                Confirmation::LeaveGroup(chat_id.clone()),
                Confirmation::Logout,
            ] {
                state.confirm = Some(confirmation);
                let _ = root(&state);
            }
            state.nav_tab = NavTab::Settings;
            for page in [
                SettingsPage::Root,
                SettingsPage::Profile,
                SettingsPage::Developer,
                SettingsPage::Account,
                SettingsPage::Privacy,
                SettingsPage::Blocked,
                SettingsPage::Notifications,
                SettingsPage::Shortcuts,
            ] {
                state.settings_page = page;
                let _ = root(&state);
            }
            state.settings_page = SettingsPage::Root;
            state.active_status_id = None;
            state.lightbox_image = None;
            state.popup = Popup::None;
            state.confirm = None;
        }
    }
}
