use super::avatar::{AvatarSubject, avatar};
use super::ellipsis::ellipsis;
use super::{
    FONT_BOLD, FONT_MEDIUM, format_chat_timestamp, header_button, horizontal_divider,
    message_preview_text,
};
use crate::model::{
    CommunitySummary, NavTab, StarredMessageItem, StatusItem, ThemeMode, UiMessage,
};
use crate::state::updates::UpdatesAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Padding};
use std::path::Path;

pub(super) fn sender_photo<'a>(state: &'a AppState, message: &UiMessage) -> Option<&'a Path> {
    if message.from_me {
        return state.account.profile_photo.as_deref();
    }
    state.photo_of(&message.sender_jid)
}

pub fn view(state: &AppState) -> Element<'_, Message> {
    match state.nav_tab {
        NavTab::Status => status_view(state),
        NavTab::Communities => communities_view(state),
        NavTab::Starred => starred_view(state),
        NavTab::Chats
        | NavTab::Calls
        | NavTab::Channels
        | NavTab::Archived
        | NavTab::NewChat
        | NavTab::Settings => status_view(state),
    }
}

pub(super) fn panel_header<'a>(
    mode: ThemeMode,
    title: &'a str,
    back: Option<Message>,
    trailing: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let p = palette(mode);
    let back_button = back.map(|message| {
        header_button(Icon::Back, p.text_primary)
            .style(styles::icon_button(mode))
            .on_press(message)
    });
    let title = text(title)
        .size(typography::PANEL_HEADER)
        .font(FONT_BOLD)
        .color(p.text_primary);

    let header_row = row![
        row![]
            .push(back_button)
            .push(title)
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        space::horizontal(),
    ]
    .push(trailing)
    .width(Length::Fill)
    .align_y(Alignment::Center);

    container(header_row)
        .width(Length::Fill)
        .height(Length::Fixed(layout::HEADER_HEIGHT))
        .padding(Padding::from([0.0, spacing::LG]))
        .center_y(Length::Fixed(layout::HEADER_HEIGHT))
        .style(styles::surface_header(mode))
        .into()
}

fn status_actions<'a>(mode: ThemeMode) -> Element<'a, Message> {
    let p = palette(mode);
    let action = |kind, message| {
        header_button(kind, p.text_primary)
            .style(styles::icon_button(mode))
            .on_press(Message::Updates(message))
    };
    row![
        action(Icon::Camera, UpdatesAction::PickStatusImage),
        action(Icon::Plus, UpdatesAction::OpenStatusCompose),
    ]
    .spacing(spacing::XS)
    .into()
}

fn status_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_ts = wacore::time::now_secs();

    let my_status = container(
        button(
            row![
                avatar(
                    mode,
                    AvatarSubject::Person,
                    state.account.profile_photo.as_deref(),
                    layout::AVATAR_ROW,
                ),
                column![
                    text("My status")
                        .size(typography::CHAT_TITLE)
                        .font(FONT_MEDIUM)
                        .color(p.text_primary),
                    text("Click to add a status update")
                        .size(typography::CHAT_PREVIEW)
                        .color(p.text_secondary),
                ]
                .spacing(spacing::XXS),
            ]
            .spacing(spacing::MD)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .style(styles::chat_row(mode, false))
        .on_press(Message::Updates(UpdatesAction::OpenStatusCompose)),
    )
    .padding(spacing::SM);

    let recent: Vec<&StatusItem> = state.statuses.iter().filter(|s| !s.seen).collect();
    let viewed: Vec<&StatusItem> = state.statuses.iter().filter(|s| s.seen).collect();

    let mut items: Vec<Element<'_, Message>> = vec![my_status.into(), horizontal_divider(mode)];

    if state.statuses.is_empty() {
        items.push(empty_pane(
            mode,
            Icon::Status,
            "No status updates",
            "Status updates from your contacts will appear here.",
        ));
    } else {
        if !recent.is_empty() {
            items.push(section_heading(mode, "RECENT", true));
            for status in recent {
                items.push(status_row(
                    mode,
                    status,
                    state.photo_of(&status.author_jid),
                    now_ts,
                ));
            }
        }
        if !viewed.is_empty() {
            items.push(section_heading(mode, "VIEWED", false));
            for status in viewed {
                items.push(status_row(
                    mode,
                    status,
                    state.photo_of(&status.author_jid),
                    now_ts,
                ));
            }
        }
    }

    container(
        column![
            panel_header(mode, "Status", None, Some(status_actions(mode))),
            scrollable(column(items).spacing(spacing::XS).width(Length::Fill))
                .height(Length::Fill)
                .direction(styles::thin_scrollbar())
                .style(styles::scrollbar(mode)),
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn status_row<'a>(
    mode: ThemeMode,
    status: &'a StatusItem,
    photo: Option<&'a Path>,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let ringed_avatar = container(avatar(mode, AvatarSubject::Person, photo, 44.0))
        .padding(2.5)
        .style(styles::avatar_ring(mode, !status.seen));

    let content = row![
        ringed_avatar,
        column![
            row![
                ellipsis(&status.author_name, typography::CHAT_TITLE, p.text_primary)
                    .font(FONT_MEDIUM),
                text(format_chat_timestamp(status.timestamp, now_ts))
                    .size(typography::CHAT_TIME)
                    .color(p.text_secondary),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
            ellipsis(
                &status.text_preview,
                typography::CHAT_PREVIEW,
                p.text_secondary
            ),
        ]
        .spacing(spacing::XS)
        .width(Length::Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    container(
        button(content)
            .width(Length::Fill)
            .padding(Padding::from([10.0, spacing::MD]))
            .style(styles::chat_row(mode, false))
            .on_press(Message::SelectStatus(status.id.clone())),
    )
    .padding(Padding::from([0.0, spacing::SM]))
    .into()
}

fn communities_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let now_ts = wacore::time::now_secs();

    let body: Element<'_, Message> = if state.communities.is_empty() {
        empty_pane(
            mode,
            Icon::Communities,
            "No communities",
            "Communities organize related groups in one place.",
        )
    } else {
        let cards: Vec<Element<'_, Message>> = state
            .communities
            .iter()
            .map(|c| {
                community_card(
                    mode,
                    c,
                    state.photo_of(c.id.as_str()),
                    state.active_chat_id.as_ref(),
                    now_ts,
                )
            })
            .collect();
        scrollable(
            column(cards)
                .spacing(spacing::MD)
                .padding(Padding::from([spacing::SM, spacing::MD]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .into()
    };

    container(
        column![panel_header(mode, "Communities", None, None), body]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

fn community_card<'a>(
    mode: ThemeMode,
    community: &'a CommunitySummary,
    photo: Option<&'a Path>,
    active_chat_id: Option<&crate::model::ChatId>,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);

    let header = row![
        avatar(mode, AvatarSubject::Group, photo, 44.0),
        column![
            ellipsis(&community.name, typography::CHAT_TITLE, p.text_primary).font(FONT_MEDIUM),
            text(format!("{} linked groups", community.subgroup_count))
                .size(typography::CHAT_TIME)
                .color(p.text_secondary),
        ]
        .spacing(spacing::XXS)
        .width(Length::Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Alignment::Center);

    let mut items: Vec<Element<'a, Message>> = vec![header.into()];

    if !community.description.trim().is_empty() {
        items.push(
            ellipsis(
                &community.description,
                typography::FILTER_CHIP,
                p.text_secondary,
            )
            .into(),
        );
    }

    if !community.subgroups.is_empty() {
        items.push(horizontal_divider(mode));
        for subgroup in &community.subgroups {
            let selected = active_chat_id == Some(&subgroup.id);
            let mut sub_row = row![
                avatar(
                    mode,
                    AvatarSubject::Group,
                    subgroup.avatar_path.as_deref(),
                    34.0,
                ),
                column![
                    row![
                        ellipsis(&subgroup.title, typography::SECTION_TITLE, p.text_primary)
                            .font(FONT_MEDIUM),
                        text(format_chat_timestamp(subgroup.last_message_ts, now_ts))
                            .size(typography::CHAT_TIME)
                            .color(p.text_secondary),
                    ]
                    .spacing(spacing::SM)
                    .align_y(Alignment::Center),
                    ellipsis(
                        &subgroup.last_message_preview,
                        typography::FILTER_CHIP,
                        p.text_secondary
                    ),
                ]
                .spacing(spacing::XXS)
                .width(Length::Fill),
            ]
            .spacing(spacing::SM)
            .align_y(Alignment::Center)
            .width(Length::Fill);

            if subgroup.unread_count > 0 {
                sub_row = sub_row.push(
                    container(
                        text(subgroup.unread_count.to_string())
                            .size(typography::UNREAD_BADGE)
                            .font(FONT_BOLD)
                            .color(p.on_accent),
                    )
                    .padding(Padding::from([2.0, 6.0]))
                    .style(styles::unread_badge(mode)),
                );
            }

            items.push(
                button(sub_row)
                    .width(Length::Fill)
                    .padding(Padding::from([8.0, spacing::SM]))
                    .style(styles::chat_row(mode, selected))
                    .on_press(Message::SelectChat(subgroup.id.clone()))
                    .into(),
            );
        }
    }

    container(column(items).spacing(spacing::SM).width(Length::Fill))
        .width(Length::Fill)
        .padding(spacing::MD)
        .style(styles::surface_elevated(mode))
        .into()
}

fn starred_view(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let now_ts = wacore::time::now_secs();

    let count_badge = if state.starred_messages.is_empty() {
        None
    } else {
        Some(
            container(
                text(state.starred_messages.len().to_string())
                    .size(typography::CHAT_TIME)
                    .font(FONT_MEDIUM)
                    .color(p.text_secondary),
            )
            .padding(Padding::from([2.0, 8.0]))
            .style(styles::search_pill_box(mode))
            .into(),
        )
    };

    let body: Element<'_, Message> = if state.starred_messages.is_empty() {
        empty_pane(
            mode,
            Icon::Starred,
            "No starred messages",
            "Star important messages in any chat to find them quickly here.",
        )
    } else {
        let rows: Vec<Element<'_, Message>> = state
            .starred_messages
            .iter()
            .map(|item| {
                let card =
                    starred_message_row(mode, item, sender_photo(state, &item.message), now_ts);
                demo_offchat_actions(state, item, card)
            })
            .collect();
        scrollable(
            column(rows)
                .spacing(spacing::SM)
                .padding(Padding::from([spacing::SM, spacing::MD]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .direction(styles::thin_scrollbar())
        .style(styles::scrollbar(mode))
        .into()
    };

    container(
        column![
            panel_header(
                mode,
                "Starred",
                Some(Message::SelectNavTab(NavTab::Settings)),
                count_badge
            ),
            body,
        ]
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(styles::surface_panel(mode))
    .into()
}

/// The demo-only disclosure is a sibling of the ordinary navigation button,
/// never nested inside it. No unstar click can become a SelectChat.
fn demo_offchat_actions<'a>(
    state: &'a AppState,
    item: &'a StarredMessageItem,
    card: Element<'a, Message>,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    if let Some((cancel, confirm)) = state.demo_offchat_menu_actions(item) {
        let controls = column![
            text("Remove this bookmark? (demo)").size(typography::CHAT_PREVIEW),
            row![
                button(text("Cancel unstar"))
                    .style(demo_unstar_link_style(mode))
                    .on_press(cancel),
                button(text("Confirm unstar (demo)"))
                    .style(demo_unstar_link_style(mode))
                    .on_press(confirm),
            ]
            .spacing(spacing::SM),
        ]
        .spacing(spacing::XS)
        .padding(spacing::SM);
        return column![card, controls]
            .spacing(spacing::XS)
            .width(Length::Fill)
            .into();
    }
    if let Some(open) = state.demo_offchat_open_action(item) {
        let disclosure = button(text("Unstar (demo)"))
            .style(demo_unstar_link_style(mode))
            .on_press(open);
        return column![card, disclosure]
            .spacing(spacing::XS)
            .width(Length::Fill)
            .into();
    }
    card
}

/// The disclosure sits on the regular white/light surface, where the
/// ordinary green link is too low-contrast for these normal-size labels.
/// Keep the existing link geometry and Dark styling; use accessible palette
/// colors for just these three new demo controls in Light, including hover.
fn demo_unstar_link_style(
    mode: ThemeMode,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    let base = styles::text_link_button(mode);
    move |theme, status| {
        let mut style = base(theme, status);
        if mode == ThemeMode::Light {
            let p = palette(mode);
            style.text_color = match status {
                button::Status::Active => p.filter_active_fg,
                button::Status::Hovered | button::Status::Pressed => p.text_primary,
                button::Status::Disabled => style.text_color,
            };
        }
        style
    }
}

fn starred_message_row<'a>(
    mode: ThemeMode,
    item: &'a StarredMessageItem,
    photo: Option<&'a Path>,
    now_ts: i64,
) -> Element<'a, Message> {
    let p = palette(mode);
    let sender = if item.message.from_me {
        "You"
    } else {
        item.message.sender_name.as_ref()
    };

    let meta_row = row![
        avatar(mode, AvatarSubject::Person, photo, 24.0),
        ellipsis(sender, typography::FILTER_CHIP, p.text_primary).font(FONT_MEDIUM),
        icon(Icon::ChevronRight, 12.0, p.text_muted),
        ellipsis(&item.chat_title, typography::FILTER_CHIP, p.text_secondary),
        text(format_chat_timestamp(item.message.timestamp, now_ts))
            .size(typography::CHAT_TIME)
            .color(p.text_muted),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let snippet_box = container(
        row![
            ellipsis(
                &message_preview_text(&item.message.content),
                typography::CHAT_PREVIEW,
                p.text_primary
            ),
            icon(Icon::Star, 13.0, p.warning),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::SM, spacing::MD]))
    .style(styles::quoted_reply_box(mode, item.message.from_me));

    button(
        column![meta_row, snippet_box]
            .spacing(spacing::SM)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(spacing::MD)
    .style(styles::chat_row(mode, false))
    .on_press(Message::SelectChat(item.chat_id.clone()))
    .into()
}

fn section_heading<'a>(mode: ThemeMode, label: &'a str, accent: bool) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        text(label)
            .size(typography::CHAT_TIME)
            .font(FONT_MEDIUM)
            .color(if accent { p.accent } else { p.text_secondary }),
    )
    .padding(Padding {
        top: spacing::MD,
        right: spacing::LG,
        bottom: spacing::XS,
        left: spacing::LG,
    })
    .into()
}

pub(super) fn empty_pane<'a>(
    mode: ThemeMode,
    kind: Icon,
    title: &'a str,
    subtitle: &'a str,
) -> Element<'a, Message> {
    let p = palette(mode);
    container(
        column![
            icon(kind, 34.0, p.text_muted),
            text(title)
                .size(typography::SECTION_TITLE)
                .font(FONT_MEDIUM)
                .color(p.text_primary),
            text(subtitle)
                .size(typography::FILTER_CHIP)
                .color(p.text_secondary),
        ]
        .spacing(spacing::SM)
        .align_x(Alignment::Center)
        .max_width(260.0),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(spacing::XXL)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::iced_theme;
    use iced::Color;

    fn luminance(color: Color) -> f32 {
        let linear = |channel: f32| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn demo_unstar_links_meet_light_text_contrast_without_altering_other_style_fields() {
        let statuses = [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
            button::Status::Disabled,
        ];
        for status in statuses {
            let dark = iced_theme(ThemeMode::Dark);
            assert_eq!(
                demo_unstar_link_style(ThemeMode::Dark)(&dark, status),
                styles::text_link_button(ThemeMode::Dark)(&dark, status),
                "Dark—including disabled—must be exactly unchanged",
            );

            let light = iced_theme(ThemeMode::Light);
            let palette = palette(ThemeMode::Light);
            let actual = demo_unstar_link_style(ThemeMode::Light)(&light, status);
            let mut expected = styles::text_link_button(ThemeMode::Light)(&light, status);
            if status != button::Status::Disabled {
                expected.text_color = match status {
                    button::Status::Active => palette.filter_active_fg,
                    button::Status::Hovered | button::Status::Pressed => palette.text_primary,
                    button::Status::Disabled => unreachable!(),
                };
                assert!(
                    contrast(actual.text_color, palette.surface_default) >= 4.5,
                    "every enabled label state needs >=4.5:1 against the actual light panel",
                );
            }
            assert_eq!(
                actual, expected,
                "only these labels' enabled light foreground changes"
            );
        }
    }
}
