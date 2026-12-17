//! WhatsApp Web's Group permissions drawer and the info drawer row that opens it.

use super::{FONT_MEDIUM, header_button};
use crate::backend::api::{GroupControls, GroupSetting};
use crate::model::{ChatDetails, RightDrawerMode, ThemeMode};
use crate::state::groups::GroupAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, text, toggler};
use iced::{Alignment, Element, Length, Padding};

const MEMBER_SETTINGS: [(GroupSetting, Icon, &str, Option<&str>); 3] = [
    (
        GroupSetting::EditInfo,
        Icon::Edit,
        "Edit group settings",
        Some(
            "This includes the name, icon, description, disappearing message timer, and the \
             ability to pin, keep or unkeep messages.",
        ),
    ),
    (
        GroupSetting::SendMessages,
        Icon::Send,
        "Send new messages",
        None,
    ),
    (
        GroupSetting::AddMembers,
        Icon::Plus,
        "Add other members",
        None,
    ),
];
const ADMIN_SETTINGS: [(GroupSetting, Icon, &str, Option<&str>); 1] = [(
    GroupSetting::ApproveMembers,
    Icon::Verified,
    "Approve new members",
    Some("When turned on, admins must approve anyone who wants to join this group."),
)];

/// Admins reach the drawer from a row of the group's info.
pub fn entry_row<'a>(state: &AppState, details: &ChatDetails) -> Option<Element<'a, Message>> {
    let mode = state.theme_mode;
    let p = palette(mode);
    state.group_controls(details).i_am_admin.then(|| {
        container(
            button(
                row![
                    icon(Icon::Settings, 18.0, p.text_secondary),
                    text("Group permissions")
                        .size(typography::MESSAGE_BODY)
                        .color(p.text_primary)
                        .width(Length::Fill),
                    icon(Icon::ChevronRight, 16.0, p.text_secondary),
                ]
                .spacing(spacing::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([10.0, spacing::SM]))
            .style(styles::drawer_row_button(mode))
            .on_press(Message::Groups(GroupAction::OpenPermissions)),
        )
        .width(Length::Fill)
        .padding(Padding::from([spacing::SM, spacing::MD]))
        .style(styles::info_drawer_section(mode))
        .into()
    })
}

fn setting_row<'a>(
    mode: ThemeMode,
    controls: &GroupControls,
    pending: &dyn Fn(GroupSetting) -> bool,
    (setting, kind, title, detail): (GroupSetting, Icon, &'static str, Option<&'static str>),
) -> Element<'a, Message> {
    let p = palette(mode);
    let on = setting.is_on(controls);
    let label = column![
        text(title)
            .size(typography::MESSAGE_BODY)
            .color(p.text_primary),
    ]
    .push(detail.map(|detail| {
        text(detail)
            .size(typography::CHAT_PREVIEW)
            .color(p.text_secondary)
    }))
    .spacing(spacing::XS)
    .width(Length::Fill);
    row![
        icon(kind, 20.0, p.text_secondary),
        label,
        toggler(on)
            .size(20.0)
            .style(styles::toggler(mode))
            .on_toggle_maybe(
                (!pending(setting))
                    .then_some(move |on| Message::Groups(GroupAction::SetSetting(setting, on))),
            ),
    ]
    .spacing(spacing::LG)
    .align_y(Alignment::Center)
    .padding(Padding::from([spacing::MD, spacing::XL]))
    .into()
}

fn group_of<'a>(
    mode: ThemeMode,
    controls: &GroupControls,
    pending: &dyn Fn(GroupSetting) -> bool,
    heading: &'static str,
    settings: &[(GroupSetting, Icon, &'static str, Option<&'static str>)],
) -> Element<'a, Message> {
    let p = palette(mode);
    let rows = settings
        .iter()
        .map(|&entry| setting_row(mode, controls, pending, entry));
    container(
        column![
            container(
                text(heading)
                    .size(typography::CONV_SUBTITLE)
                    .color(p.text_secondary),
            )
            .padding(Padding::from([spacing::MD, spacing::XL])),
        ]
        .extend(rows),
    )
    .width(Length::Fill)
    .style(styles::info_drawer_section(mode))
    .into()
}

pub fn drawer(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let header = container(
        row![
            header_button(Icon::Back, p.text_secondary)
                .style(styles::icon_button(mode))
                .on_press(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo)),
            text("Group permissions")
                .size(typography::CONV_HEADER_TITLE)
                .font(FONT_MEDIUM)
                .color(p.text_primary),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_HEIGHT))
    .padding(Padding::from([0.0, spacing::MD]))
    .center_y(Length::Fixed(layout::HEADER_HEIGHT))
    .style(styles::surface_header(mode));
    let details = state.active_group_details();
    let controls = details
        .map(|details| state.group_controls(details))
        .unwrap_or_default();
    let pending = |setting| {
        details.is_some_and(|details| state.group_setting_pending(&details.chat_id, setting))
    };
    let body = column![
        group_of(mode, &controls, &pending, "Members can:", &MEMBER_SETTINGS),
        group_of(mode, &controls, &pending, "Admins can:", &ADMIN_SETTINGS),
    ]
    .spacing(spacing::SM);
    column![
        header,
        scrollable(body)
            .height(Length::Fill)
            .direction(styles::thin_scrollbar())
            .style(styles::scrollbar(mode)),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
