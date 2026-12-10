use super::FONT_BOLD;
use super::avatar::{AvatarSubject, avatar};
use super::press::press;
use crate::model::{NavTab, ThemeMode};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::{button, column, container, space, stack, text, tooltip};
use iced::{Alignment, Element, Length, Padding};

pub fn view(state: &AppState, compact: bool) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let rail = Rail {
        mode,
        press: !state.motion.reduced(),
    };
    let rail_width = if compact {
        layout::NAV_RAIL_COMPACT_WIDTH
    } else {
        layout::NAV_RAIL_WIDTH
    };

    let has_unseen_status = state.statuses.iter().any(|s| !s.seen);

    let chats_btn = badged_rail_button(
        rail,
        Icon::Chats,
        "Chats",
        matches!(
            state.nav_tab,
            NavTab::Chats | NavTab::Archived | NavTab::NewChat | NavTab::LockedChats
        ),
        Message::SelectNavTab(NavTab::Chats),
        (state.total_unread > 0).then(|| unread_pill(mode, state.total_unread)),
    );

    let calls_btn = rail_button(
        rail,
        Icon::Phone,
        "Calls",
        state.nav_tab == NavTab::Calls,
        Message::SelectNavTab(NavTab::Calls),
    );

    let status_btn = badged_rail_button(
        rail,
        Icon::Status,
        "Status",
        state.nav_tab == NavTab::Status,
        Message::SelectNavTab(NavTab::Status),
        has_unseen_status.then(|| status_dot(mode)),
    );

    let channels_btn = rail_button(
        rail,
        Icon::Channels,
        "Channels",
        state.nav_tab == NavTab::Channels,
        Message::SelectNavTab(NavTab::Channels),
    );

    let communities_btn = rail_button(
        rail,
        Icon::Communities,
        "Communities",
        state.nav_tab == NavTab::Communities,
        Message::SelectNavTab(NavTab::Communities),
    );

    let in_settings = matches!(state.nav_tab, NavTab::Settings | NavTab::Starred);

    let settings_btn = rail_button(
        rail,
        Icon::Settings,
        "Settings",
        in_settings,
        Message::SelectNavTab(NavTab::Settings),
    );

    let profile_btn = with_tooltip(
        mode,
        press(
            button(avatar(
                mode,
                AvatarSubject::Person,
                state.account.profile_photo.as_deref(),
                layout::AVATAR_SM,
            ))
            .padding(spacing::XS)
            .style(styles::rail_icon_button(mode, in_settings))
            .on_press(Message::SelectNavTab(NavTab::Settings)),
            rail.press,
        ),
        "Profile",
    );

    let top_group = column![
        chats_btn,
        calls_btn,
        status_btn,
        channels_btn,
        communities_btn
    ]
    .spacing(6.0)
    .align_x(Alignment::Center);

    let media_btn = rail_button(
        rail,
        Icon::Image,
        "Media",
        state.nav_tab == NavTab::Media,
        Message::SelectNavTab(NavTab::Media),
    );

    let bottom_group = column![media_btn, settings_btn, profile_btn]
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

#[derive(Debug, Clone, Copy)]
struct Rail {
    mode: ThemeMode,
    /// False under reduced motion.
    press: bool,
}

fn rail_button<'a>(
    rail: Rail,
    kind: Icon,
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message> {
    badged_rail_button(rail, kind, label, active, on_press, None)
}

fn badged_rail_button<'a>(
    rail: Rail,
    kind: Icon,
    label: &'a str,
    active: bool,
    on_press: Message,
    badge: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mode = rail.mode;
    let p = palette(mode);
    let fg = if active {
        p.text_primary
    } else {
        p.text_secondary
    };

    let btn = button(
        container(icon(kind, layout::HEADER_ICON, fg))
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

    with_tooltip(mode, press(content, rail.press), label)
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
