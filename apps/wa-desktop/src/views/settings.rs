use super::avatar::{AvatarSubject, avatar};
use super::{
    FONT_BOLD, FONT_MEDIUM, account_settings, app_lock, audio_devices, header_button,
    horizontal_divider,
};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, AuthState, Confirmation, DemoMode, MemoryStats, NavTab,
    SettingsPage, ThemeMode,
};
use crate::state::account::AccountAction;
use crate::state::audio_devices::AudioDeviceAction;
use crate::state::motion::MotionAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, toggler};
use iced::{Alignment, Background, Color, Element, Length, Padding};

const SQLITE_CACHE_CAP_MIB: f64 = 1.0;
const PROFILE_AVATAR: f32 = 160.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let (title, back, content) = match state.settings_page {
        SettingsPage::Root => ("Settings", None, root_page(state)),
        SettingsPage::Profile => ("Profile", Some(SettingsPage::Root), profile_page(state)),
        SettingsPage::Developer => (
            "Developer",
            Some(SettingsPage::Root),
            developer_panel(state),
        ),
        SettingsPage::Account => ("Account", Some(SettingsPage::Root), account_page(state)),
        SettingsPage::Privacy => (
            "Privacy",
            Some(SettingsPage::Root),
            account_settings::privacy_page(state, blocked_row(state), app_lock_row(state)),
        ),
        SettingsPage::AppLock => (
            "App lock",
            Some(SettingsPage::Privacy),
            app_lock::settings_page(state),
        ),
        SettingsPage::Blocked => (
            "Blocked contacts",
            Some(SettingsPage::Privacy),
            account_settings::blocked_page(state),
        ),
        SettingsPage::Chats => (
            "Chats",
            Some(SettingsPage::Root),
            super::chats_settings::page(state),
        ),
        SettingsPage::MediaUploadQuality => (
            "Media upload quality",
            Some(SettingsPage::Chats),
            super::chats_settings::upload_quality_page(state),
        ),
        SettingsPage::Notifications => (
            "Notifications",
            Some(SettingsPage::Root),
            super::notification_settings::page(state),
        ),
        SettingsPage::Shortcuts => (
            "Keyboard shortcuts",
            Some(SettingsPage::Root),
            account_settings::shortcuts_page(mode),
        ),
        SettingsPage::AudioDevices => (
            audio_devices::TITLE,
            Some(SettingsPage::Root),
            audio_devices::settings_page(state),
        ),
    };

    let body = scrollable(content)
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode));

    container(
        column![header(mode, title, back), body]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn header<'a>(mode: ThemeMode, title: &'a str, back: Option<SettingsPage>) -> Element<'a, Message> {
    let p = palette(mode);
    let back_button = back.map(|page| {
        header_button(Icon::Back, p.text_primary)
            .style(styles::icon_button(mode))
            .on_press(Message::OpenSettingsPage(page))
    });

    container(
        row![]
            .push(back_button)
            .push(
                text(title)
                    .size(typography::PANEL_HEADER)
                    .font(FONT_BOLD)
                    .color(p.text_primary),
            )
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::LG]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode))
    .into()
}

struct SelfProfile<'a> {
    name: &'a str,
    phone: String,
    about: &'a str,
}

fn self_profile(auth: &AuthState) -> SelfProfile<'_> {
    let AuthState::Connected {
        self_jid,
        self_name,
        self_about,
    } = auth
    else {
        return SelfProfile {
            name: "WhatsApp User",
            phone: "Not linked".to_string(),
            about: "",
        };
    };
    let user = self_jid.split('@').next().unwrap_or_default();
    SelfProfile {
        name: if self_name.trim().is_empty() {
            "WhatsApp User"
        } else {
            self_name
        },
        phone: format!("+{user}"),
        about: self_about,
    }
}

fn page_row<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    page: SettingsPage,
) -> Element<'a, Message> {
    settings_row(
        mode,
        kind,
        label,
        icon(Icon::ChevronRight, 14.0, palette(mode).text_muted),
        Message::OpenSettingsPage(page),
    )
}

fn account_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let profile = self_profile(&state.auth);
    account_settings::account_page(
        mode,
        profile.name,
        profile.phone,
        [
            page_row(mode, Icon::Edit, "Edit profile", SettingsPage::Profile),
            logout_row(mode),
        ],
    )
}

fn blocked_row(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let count = text(state.account.blocked.len().to_string())
        .size(typography::FILTER_CHIP)
        .color(palette(mode).text_secondary);
    settings_row(
        mode,
        Icon::Block,
        "Blocked contacts",
        count,
        Message::OpenSettingsPage(SettingsPage::Blocked),
    )
}

fn app_lock_row(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let summary = text(state.app_lock.summary())
        .size(typography::FILTER_CHIP)
        .color(palette(mode).text_secondary);
    settings_row(
        mode,
        Icon::Lock,
        "App lock",
        summary,
        Message::OpenSettingsPage(SettingsPage::AppLock),
    )
}

fn root_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let profile = self_profile(&state.auth);

    let profile_row = button(
        row![
            avatar(
                mode,
                AvatarSubject::Person,
                state.account.profile_photo.as_deref(),
                layout::AVATAR_ROW + 20.0
            ),
            column![
                text(profile.name)
                    .size(typography::PANEL_HEADER)
                    .color(p.text_primary)
                    .shaping(text::Shaping::Advanced),
                text(profile.about)
                    .size(typography::CHAT_PREVIEW)
                    .color(p.text_secondary)
                    .shaping(text::Shaping::Advanced),
            ]
            .spacing(spacing::XS)
            .width(Length::Fill),
        ]
        .spacing(spacing::LG)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::menu_item_button(mode))
    .on_press(Message::OpenSettingsPage(SettingsPage::Profile));

    column![
        profile_row,
        horizontal_divider(mode),
        page_row(
            mode,
            Icon::PersonSilhouette,
            "Account",
            SettingsPage::Account
        ),
        page_row(mode, Icon::Lock, "Privacy", SettingsPage::Privacy),
        page_row(mode, Icon::Chats, "Chats", SettingsPage::Chats),
        page_row(
            mode,
            Icon::Mute,
            "Notifications",
            SettingsPage::Notifications
        ),
        page_row(
            mode,
            Icon::EmojiSymbols,
            "Keyboard shortcuts",
            SettingsPage::Shortcuts
        ),
        settings_row(
            mode,
            Icon::Mic,
            audio_devices::TITLE,
            icon(Icon::ChevronRight, 14.0, p.text_muted),
            Message::AudioDevices(AudioDeviceAction::OpenSettings),
        ),
        motion_row(mode, state.motion.reduced()),
        settings_row(
            mode,
            Icon::Starred,
            "Starred messages",
            icon(Icon::ChevronRight, 14.0, p.text_muted),
            Message::SelectNavTab(NavTab::Starred),
        ),
        page_row(mode, Icon::Info, "Developer", SettingsPage::Developer),
        logout_row(mode),
    ]
    .spacing(spacing::XS)
    .padding(spacing::SM)
    .width(Length::Fill)
    .into()
}

fn profile_page(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let profile = self_profile(&state.auth);

    let photo = column![
        avatar(
            mode,
            AvatarSubject::Person,
            state.account.profile_photo.as_deref(),
            PROFILE_AVATAR
        ),
        button(
            text("Change photo")
                .size(typography::FILTER_CHIP)
                .font(FONT_MEDIUM)
        )
        .padding(Padding::from([8.0, 14.0]))
        .style(styles::secondary_pill_button(mode))
        .on_press(Message::Account(AccountAction::PickProfilePhoto)),
    ]
    .spacing(spacing::MD)
    .align_x(Alignment::Center);

    column![
        container(photo)
            .width(Length::Fill)
            .center_x(Length::Fill)
            .padding(spacing::XL),
        profile_field(
            mode,
            "Your name",
            "Your display name",
            &state.profile_name_draft,
            Message::UpdateProfileNameInput,
            Message::SaveProfileName,
        ),
        text("This name will be visible to your WhatsApp contacts.")
            .size(typography::CHAT_TIME)
            .color(p.text_secondary),
        profile_field(
            mode,
            "About",
            "Your about status",
            &state.profile_about_draft,
            Message::UpdateProfileAboutInput,
            Message::SaveProfileAbout,
        ),
        column![
            text("Phone")
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
            text(profile.phone)
                .size(typography::SECTION_TITLE)
                .color(p.text_primary),
        ]
        .spacing(spacing::XS),
    ]
    .spacing(spacing::LG)
    .padding(Padding::from([spacing::SM, spacing::XL]))
    .width(Length::Fill)
    .into()
}

fn profile_field<'a>(
    mode: ThemeMode,
    label: &'a str,
    placeholder: &'a str,
    draft: &'a str,
    on_input: fn(String) -> Message,
    on_save: Message,
) -> Element<'a, Message> {
    let p = palette(mode);
    column![
        text(label)
            .size(typography::CHAT_TIME)
            .color(p.text_secondary),
        row![
            text_input(placeholder, draft)
                .on_input(on_input)
                .on_submit(on_save.clone())
                .size(typography::CHAT_PREVIEW)
                .padding(Padding::from([8.0, 12.0]))
                .width(Length::Fill)
                .style(styles::search_input(mode)),
            button(text("Save").size(typography::FILTER_CHIP).font(FONT_MEDIUM),)
                .padding(Padding::from([8.0, 14.0]))
                .style(styles::primary_pill_button(mode))
                .on_press(on_save),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    ]
    .spacing(spacing::XS)
    .into()
}

fn row_content<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    trailing: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let p = palette(mode);
    row![
        icon(kind, 19.0, p.text_secondary),
        text(label)
            .size(typography::SECTION_TITLE)
            .color(p.text_primary)
            .width(Length::Fill),
        trailing.into(),
    ]
    .spacing(spacing::LG)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn settings_row<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    trailing: impl Into<Element<'a, Message>>,
    on_press: Message,
) -> Element<'a, Message> {
    button(row_content(mode, kind, label, trailing))
        .width(Length::Fill)
        .padding(Padding::from([14.0, spacing::MD]))
        .style(styles::menu_item_button(mode))
        .on_press(on_press)
        .into()
}

fn motion_row<'a>(mode: ThemeMode, reduced: bool) -> Element<'a, Message> {
    let switch = toggler(reduced)
        .size(20.0)
        .style(styles::toggler(mode))
        .on_toggle(|reduced| Message::Motion(MotionAction::SetReduced(reduced)));
    container(row_content(mode, Icon::Play, "Reduce motion", switch))
        .width(Length::Fill)
        .padding(Padding::from([8.0, spacing::MD]))
        .into()
}

fn developer_panel(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let session_mode = match state.config.demo_mode {
        DemoMode::Live => "Live WhatsApp Web session",
        DemoMode::DemoChats => "Interactive Demo Chats preview",
        DemoMode::DemoPairing => "Pairing Preview mode",
    };

    column![
        diagnostics(mode, &state.memory_stats),
        horizontal_divider(mode),
        metric_row(mode, "Mode", session_mode.to_string(), p.text_primary),
        column![
            text("Data dir")
                .size(typography::FILTER_CHIP)
                .color(p.text_secondary),
            text(state.config.data_dir.display().to_string())
                .size(typography::FILTER_CHIP)
                .color(p.text_primary)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(spacing::XXS),
    ]
    .spacing(spacing::SM)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .width(Length::Fill)
    .into()
}

fn diagnostics<'a>(mode: ThemeMode, stats: &MemoryStats) -> Element<'a, Message> {
    let p = palette(mode);

    let vm_rss_mib = kib_to_mib(stats.vm_rss_kib);
    let rss_anon_mib = kib_to_mib(stats.rss_anon_kib);
    let rss_file_mib = kib_to_mib(stats.rss_file_kib);
    let media_used_mib = bytes_to_mib(stats.media_lru_bytes as u64);
    let media_budget_mib = bytes_to_mib(stats.media_lru_budget_bytes as u64).max(0.1);
    let sdk_mib = bytes_to_mib(stats.sdk_estimated_bytes);
    let db_mib = bytes_to_mib(stats.db_size_bytes);

    let rss_color = if vm_rss_mib > 0.0 && vm_rss_mib < 100.0 {
        p.accent
    } else if vm_rss_mib >= 100.0 {
        p.warning
    } else {
        p.text_primary
    };

    let header = row![
        text("RAM & Resource Diagnostics")
            .size(typography::SECTION_TITLE)
            .font(FONT_MEDIUM)
            .color(p.text_primary),
        space::horizontal(),
        button(
            row![
                icon(Icon::Refresh, 13.0, p.text_primary),
                text("Refresh")
                    .size(typography::CHAT_TIME)
                    .font(FONT_MEDIUM),
            ]
            .spacing(spacing::XS)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([5.0, 10.0]))
        .style(styles::secondary_pill_button(mode))
        .on_press(Message::RefreshMemoryStats),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let window_ratio =
        (stats.ui_cached_messages as f32 / ACTIVE_MESSAGE_WINDOW_LIMIT as f32).clamp(0.0, 1.0);
    let media_ratio = (media_used_mib / media_budget_mib).clamp(0.0, 1.0) as f32;

    column![
        header,
        horizontal_divider(mode),
        metric_row(
            mode,
            "Process VmRSS",
            format!("{vm_rss_mib:.1} MiB"),
            rss_color,
        ),
        metric_row(
            mode,
            "Anonymous Heap (RssAnon)",
            format!("{rss_anon_mib:.1} MiB"),
            p.text_primary,
        ),
        metric_row(
            mode,
            "File-Backed (RssFile)",
            format!("{rss_file_mib:.1} MiB"),
            p.text_secondary,
        ),
        horizontal_divider(mode),
        metric_row(
            mode,
            "Active Window Messages",
            format!(
                "{} / {}",
                stats.ui_cached_messages, ACTIVE_MESSAGE_WINDOW_LIMIT
            ),
            p.text_primary,
        ),
        usage_bar(mode, window_ratio),
        metric_row(
            mode,
            "Decoded Media LRU",
            format!(
                "{media_used_mib:.1} / {media_budget_mib:.1} MiB ({} items)",
                stats.media_lru_entries
            ),
            p.text_primary,
        ),
        usage_bar(mode, media_ratio),
        metric_row(
            mode,
            "SQLite Cache Cap",
            format!("{SQLITE_CACHE_CAP_MIB:.0} MiB (DB {db_mib:.2} MiB)"),
            p.text_secondary,
        ),
        metric_row(
            mode,
            "whatsapp-rust Caches",
            format!("{sdk_mib:.2} MiB ({} chats)", stats.ui_cached_chats),
            p.text_secondary,
        ),
    ]
    .spacing(spacing::SM)
    .width(Length::Fill)
    .into()
}

fn logout_row<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    button(
        row![
            icon(Icon::Logout, 19.0, p.danger),
            text("Log out")
                .size(typography::SECTION_TITLE)
                .color(p.danger),
        ]
        .spacing(spacing::LG)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([14.0, spacing::MD]))
    .style(styles::danger_row_button(mode))
    .on_press(Message::RequestConfirm(Confirmation::Logout))
    .into()
}

fn metric_row<'a>(
    mode: ThemeMode,
    label: &'a str,
    value: String,
    value_color: Color,
) -> Element<'a, Message> {
    let p = palette(mode);
    row![
        text(label)
            .size(typography::FILTER_CHIP)
            .color(p.text_secondary)
            .width(Length::Fill),
        text(value)
            .size(typography::FILTER_CHIP)
            .font(FONT_MEDIUM)
            .color(value_color),
    ]
    .spacing(spacing::SM)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn usage_bar<'a>(mode: ThemeMode, ratio: f32) -> Element<'a, Message> {
    let p = palette(mode);
    let fill_portion =
        ((ratio.clamp(0.0, 1.0) * 100.0).round() as u16).max(if ratio > 0.0 { 2 } else { 0 });
    let rem_portion = 100_u16.saturating_sub(fill_portion);

    let bar_row: Element<'a, Message> = if fill_portion == 0 {
        space()
            .width(Length::Fill)
            .height(Length::Fixed(5.0))
            .into()
    } else if rem_portion == 0 {
        container(space())
            .width(Length::Fill)
            .height(Length::Fixed(5.0))
            .style(move |_theme| container::Style {
                background: Some(Background::Color(p.accent)),
                border: border::rounded(radius::PILL),
                ..Default::default()
            })
            .into()
    } else {
        row![
            container(space())
                .width(Length::FillPortion(fill_portion))
                .height(Length::Fixed(5.0))
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(p.accent)),
                    border: border::rounded(radius::PILL),
                    ..Default::default()
                }),
            space().width(Length::FillPortion(rem_portion)),
        ]
        .width(Length::Fill)
        .height(Length::Fixed(5.0))
        .into()
    };

    container(bar_row)
        .width(Length::Fill)
        .height(Length::Fixed(5.0))
        .style(move |_theme| container::Style {
            background: Some(Background::Color(p.surface_default)),
            border: border::rounded(radius::PILL),
            ..Default::default()
        })
        .into()
}

pub(super) fn kib_to_mib(kib: u64) -> f64 {
    kib as f64 / 1024.0
}

pub(super) fn bytes_to_mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::api::DisappearingTimer;

    fn press(state: &mut AppState, label: &str) {
        let messages: Vec<_> = {
            let mut ui = iced_test::simulator(view(state));
            ui.click(label).expect(label);
            ui.into_messages().collect()
        };
        for message in messages {
            let _ = state.update(message);
        }
    }

    #[test]
    fn privacy_leads_to_the_blocked_list_and_the_default_timer() {
        let (mut state, _) = crate::views::test_state("privacy_settings");

        press(&mut state, "Privacy");
        press(&mut state, "7 days");
        press(&mut state, "Blocked contacts");

        assert_eq!(state.account.default_timer, DisappearingTimer::Week);
        assert_eq!(state.settings_page, SettingsPage::Blocked);
    }

    #[test]
    fn memory_unit_conversions_are_exact() {
        assert!((kib_to_mib(46_080) - 45.0).abs() < 1e-6);
        assert!((bytes_to_mib(8 * 1024 * 1024) - 8.0).abs() < 1e-6);
    }
}
