use super::{FONT_BOLD, FONT_MEDIUM, FONT_SEMIBOLD, avatar_badge, horizontal_divider};
use crate::model::{
    ACTIVE_MESSAGE_WINDOW_LIMIT, AuthState, DemoMode, MemoryStats, ThemeMode,
    avatar_color_index_for,
};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, radius, spacing, styles, typography};
use iced::border;
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, toggler};
use iced::{Alignment, Background, Color, Element, Length, Padding};

const SQLITE_CACHE_CAP_MIB: f64 = 1.0;

pub fn view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    let header = container(
        row![
            text("Settings")
                .size(typography::PANEL_HEADER)
                .font(FONT_BOLD)
                .color(p.text_primary),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::LG]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));

    let body = scrollable(
        column![
            profile_card(state),
            appearance_card(mode),
            diagnostics_card(mode, &state.memory_stats),
            account_card(state),
        ]
        .spacing(spacing::MD)
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .width(Length::Fill),
    )
    .height(Length::Fill)
    .style(styles::scrollbar(mode));

    container(
        column![header, body]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn profile_card(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    let (jid_display, name_display, about_display, color_idx) = match &state.auth {
        AuthState::Connected {
            self_jid,
            self_name,
            self_about,
        } => {
            let short_jid = self_jid.split('@').next().unwrap_or(self_jid.as_ref());
            let name = if self_name.trim().is_empty() {
                "WhatsApp User"
            } else {
                self_name.as_str()
            };
            let about = if self_about.trim().is_empty() {
                "Available"
            } else {
                self_about.as_str()
            };
            (short_jid, name, about, avatar_color_index_for(self_jid))
        }
        _ => ("Not linked", "WhatsApp User", "Available", 0),
    };

    let hero = row![
        avatar_badge(mode, name_display, color_idx, 54.0, 18.0),
        column![
            text(name_display)
                .size(typography::CHAT_TITLE)
                .font(FONT_SEMIBOLD)
                .color(p.text_primary),
            text(jid_display)
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
            text(about_display)
                .size(typography::FILTER_CHIP)
                .color(p.text_muted),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let name_editor = column![
        text("Push name")
            .size(typography::CHAT_TIME)
            .font(FONT_SEMIBOLD)
            .color(p.text_secondary),
        row![
            text_input("Your display name", &state.profile_name_draft)
                .on_input(Message::UpdateProfileNameInput)
                .on_submit(Message::SaveProfileName)
                .size(typography::CHAT_PREVIEW)
                .padding(Padding::from([8.0, 12.0]))
                .width(Length::Fill)
                .style(styles::search_input(mode)),
            button(
                text("Save")
                    .size(typography::FILTER_CHIP)
                    .font(FONT_SEMIBOLD),
            )
            .padding(Padding::from([8.0, 14.0]))
            .style(styles::primary_pill_button(mode))
            .on_press(Message::SaveProfileName),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    ]
    .spacing(spacing::XS);

    let about_editor = column![
        text("About")
            .size(typography::CHAT_TIME)
            .font(FONT_SEMIBOLD)
            .color(p.text_secondary),
        row![
            text_input("Your about status", &state.profile_about_draft)
                .on_input(Message::UpdateProfileAboutInput)
                .on_submit(Message::SaveProfileAbout)
                .size(typography::CHAT_PREVIEW)
                .padding(Padding::from([8.0, 12.0]))
                .width(Length::Fill)
                .style(styles::search_input(mode)),
            button(
                text("Save")
                    .size(typography::FILTER_CHIP)
                    .font(FONT_SEMIBOLD),
            )
            .padding(Padding::from([8.0, 14.0]))
            .style(styles::primary_pill_button(mode))
            .on_press(Message::SaveProfileAbout),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    ]
    .spacing(spacing::XS);

    container(
        column![hero, horizontal_divider(mode), name_editor, about_editor,]
            .spacing(spacing::MD)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::surface_elevated(mode))
    .into()
}

fn appearance_card<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    let is_dark = mode == ThemeMode::Dark;

    let dark_chip = button(
        row![
            icon(
                Icon::Moon,
                14.0,
                if is_dark {
                    p.filter_active_fg
                } else {
                    p.filter_inactive_fg
                },
            ),
            text("WDS Dark")
                .size(typography::FILTER_CHIP)
                .font(if is_dark { FONT_SEMIBOLD } else { FONT_MEDIUM }),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([7.0, 14.0]))
    .style(styles::filter_chip(mode, is_dark))
    .on_press_maybe((!is_dark).then_some(Message::ToggleTheme));

    let light_chip = button(
        row![
            icon(
                Icon::Sun,
                14.0,
                if !is_dark {
                    p.filter_active_fg
                } else {
                    p.filter_inactive_fg
                },
            ),
            text("WDS Light")
                .size(typography::FILTER_CHIP)
                .font(if !is_dark { FONT_SEMIBOLD } else { FONT_MEDIUM }),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([7.0, 14.0]))
    .style(styles::filter_chip(mode, !is_dark))
    .on_press_maybe(is_dark.then_some(Message::ToggleTheme));

    let toggle_row = row![
        text("Dark mode")
            .size(typography::CHAT_PREVIEW)
            .color(p.text_primary),
        space::horizontal(),
        toggler(is_dark)
            .on_toggle(|_| Message::ToggleTheme)
            .style(styles::toggler(mode)),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    container(
        column![
            text("Appearance")
                .size(typography::SECTION_TITLE)
                .font(FONT_SEMIBOLD)
                .color(p.text_primary),
            row![dark_chip, light_chip].spacing(spacing::SM),
            toggle_row,
        ]
        .spacing(spacing::MD)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::surface_elevated(mode))
    .into()
}

fn diagnostics_card<'a>(mode: ThemeMode, stats: &MemoryStats) -> Element<'a, Message> {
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
            .font(FONT_SEMIBOLD)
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

    container(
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
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::surface_elevated(mode))
    .into()
}

fn account_card(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);

    let session_mode = match state.config.demo_mode {
        DemoMode::Live => "Live WhatsApp Web session",
        DemoMode::DemoChats => "Interactive Demo Chats preview",
        DemoMode::DemoPairing => "Pairing Preview mode",
    };

    let data_dir = state.config.data_dir.display().to_string();

    container(
        column![
            text("Account & Session")
                .size(typography::SECTION_TITLE)
                .font(FONT_SEMIBOLD)
                .color(p.text_primary),
            metric_row(mode, "Mode", session_mode.to_string(), p.text_primary),
            metric_row(mode, "Data dir", data_dir, p.text_secondary),
            horizontal_divider(mode),
            button(
                row![
                    icon(Icon::Logout, 16.0, p.danger),
                    text("Log out")
                        .size(typography::SECTION_TITLE)
                        .font(FONT_SEMIBOLD)
                        .color(p.danger),
                ]
                .spacing(spacing::SM)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([10.0, spacing::MD]))
            .style(styles::danger_row_button(mode))
            .on_press(Message::Logout),
        ]
        .spacing(spacing::SM)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::surface_elevated(mode))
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
            .font(FONT_SEMIBOLD)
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

    #[test]
    fn memory_unit_conversions_are_exact() {
        assert!((kib_to_mib(46_080) - 45.0).abs() < 1e-6);
        assert!((bytes_to_mib(8 * 1024 * 1024) - 8.0).abs() < 1e-6);
    }
}
