use super::{FONT_BOLD, avatar_badge};
use crate::model::{AuthState, NavTab, ThemeMode, avatar_color_index_for};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{button, column, container, space, stack, text, tooltip};
use iced::{Alignment, Element, Length, Padding};

pub fn view(state: &AppState, compact: bool) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let rail_width = if compact {
        layout::NAV_RAIL_COMPACT_WIDTH
    } else {
        layout::NAV_RAIL_WIDTH
    };

    let has_unseen_status = state.statuses.iter().any(|s| !s.seen);

    let chats_btn = badged_rail_button(
        mode,
        Icon::Chats,
        "Chats",
        state.nav_tab == NavTab::Chats,
        Message::SelectNavTab(NavTab::Chats),
        (state.total_unread > 0).then(|| unread_pill(mode, state.total_unread)),
    );

    let status_btn = badged_rail_button(
        mode,
        Icon::Status,
        "Status",
        state.nav_tab == NavTab::Status,
        Message::SelectNavTab(NavTab::Status),
        has_unseen_status.then(|| status_dot(mode)),
    );

    let channels_btn = rail_button(
        mode,
        Icon::Channels,
        "Channels",
        state.nav_tab == NavTab::Channels,
        Message::SelectNavTab(NavTab::Channels),
    );

    let communities_btn = rail_button(
        mode,
        Icon::Communities,
        "Communities",
        state.nav_tab == NavTab::Communities,
        Message::SelectNavTab(NavTab::Communities),
    );

    let divider = container(space())
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(1.0))
        .style(styles::rail_divider(mode));

    let archived_btn = rail_button(
        mode,
        Icon::Archived,
        "Archived",
        state.nav_tab == NavTab::Archived,
        Message::SelectNavTab(NavTab::Archived),
    );

    let starred_btn = rail_button(
        mode,
        Icon::Starred,
        "Starred messages",
        state.nav_tab == NavTab::Starred,
        Message::SelectNavTab(NavTab::Starred),
    );

    let (theme_icon, theme_tip) = match mode {
        ThemeMode::Dark => (Icon::Sun, "Switch to Light mode"),
        ThemeMode::Light => (Icon::Moon, "Switch to Dark mode"),
    };
    let theme_btn = rail_button(mode, theme_icon, theme_tip, false, Message::ToggleTheme);

    let settings_btn = rail_button(
        mode,
        Icon::Settings,
        "Settings",
        state.nav_tab == NavTab::Settings,
        Message::SelectNavTab(NavTab::Settings),
    );

    let (profile_name, profile_color_idx) = match &state.auth {
        AuthState::Connected {
            self_jid,
            self_name,
            ..
        } => {
            let label = if self_name.trim().is_empty() {
                "ME"
            } else {
                self_name.as_str()
            };
            (label, avatar_color_index_for(self_jid))
        }
        _ => ("ME", 0),
    };

    let profile_btn = with_tooltip(
        mode,
        button(avatar_badge(
            mode,
            profile_name,
            profile_color_idx,
            layout::AVATAR_SM,
            11.0,
        ))
        .padding(spacing::XS)
        .style(styles::rail_icon_button(
            mode,
            state.nav_tab == NavTab::Settings,
        ))
        .on_press(Message::SelectNavTab(NavTab::Settings)),
        "Profile",
    );

    let top_group = column![
        chats_btn,
        status_btn,
        channels_btn,
        communities_btn,
        container(divider).padding(Padding::from([spacing::XS, 0.0])),
        archived_btn,
        starred_btn,
    ]
    .spacing(6.0)
    .align_x(Alignment::Center);

    let bottom_group = column![theme_btn, settings_btn, profile_btn]
        .spacing(8.0)
        .align_x(Alignment::Center);

    container(
        column![top_group, space::vertical(), bottom_group]
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::Fixed(rail_width))
    .height(Length::Fill)
    .padding(Padding::from([spacing::MD, 0.0]))
    .style(styles::nav_rail(mode))
    .into()
}

fn rail_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    badged_rail_button(mode, kind, label, active, on_press, None)
}

fn badged_rail_button<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'a str,
    active: bool,
    on_press: Message,
    badge: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let fg = if active {
        p.text_primary
    } else {
        p.text_secondary
    };

    let btn = button(
        container(icon(kind, 20.0, fg))
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .center_x(Length::Fixed(40.0))
            .center_y(Length::Fixed(40.0)),
    )
    .padding(0)
    .style(styles::rail_icon_button(mode, active))
    .on_press(on_press);

    let content: Element<'a, Message> = if let Some(overlay) = badge {
        stack![
            btn,
            container(overlay)
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(40.0))
                .align_x(Horizontal::Right)
                .align_y(Vertical::Top),
        ]
        .width(Length::Fixed(40.0))
        .height(Length::Fixed(40.0))
        .into()
    } else {
        btn.into()
    };

    with_tooltip(mode, content, label)
}

fn unread_pill<'a>(mode: ThemeMode, count: u32) -> Element<'a, Message> {
    let p = palette(mode);
    let label = if count > 99 {
        "99+".to_string()
    } else {
        count.to_string()
    };
    container(text(label).size(10.0).font(FONT_BOLD).color(p.on_accent))
        .padding(Padding::from([1.0, 5.0]))
        .style(styles::unread_badge(mode))
        .into()
}

fn status_dot<'a>(mode: ThemeMode) -> Element<'a, Message> {
    container(space())
        .width(Length::Fixed(9.0))
        .height(Length::Fixed(9.0))
        .style(styles::online_dot(mode))
        .into()
}

fn with_tooltip<'a>(
    mode: ThemeMode,
    content: impl Into<Element<'a, Message>>,
    tip: &'a str,
) -> Element<'a, Message> {
    let p = palette(mode);
    tooltip(
        content,
        container(text(tip).size(typography::CHAT_TIME).color(p.text_primary))
            .padding(Padding::from([spacing::XS, spacing::SM]))
            .style(styles::context_menu(mode)),
        tooltip::Position::Right,
    )
    .gap(8.0)
    .into()
}
