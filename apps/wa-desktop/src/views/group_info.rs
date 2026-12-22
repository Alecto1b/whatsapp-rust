//! Group info surfaces: the editable subject and description, and the invite link drawer.

use super::avatar::{AvatarSubject, avatar};
use super::{FONT_MEDIUM, header_button, pairing};
use crate::model::{ChatDetails, RightDrawerMode, ThemeMode};
use crate::state::group_info::{
    GROUP_INFO_EDIT_ID, InfoEdit, InfoField, can_edit_info, checked_group_subject,
};
use crate::state::groups::GroupAction;
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, layout, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use std::sync::Arc;

const INVITE_AVATAR: f32 = 56.0;

fn editing<'a>(
    state: &'a AppState,
    details: &ChatDetails,
    field: InfoField,
) -> Option<&'a InfoEdit> {
    state
        .groups
        .editing
        .as_ref()
        .filter(|edit| edit.chat_id == details.chat_id && edit.field == field)
}

fn may_edit(state: &AppState, details: &ChatDetails) -> bool {
    can_edit_info(&state.group_controls(details))
}

/// An underlined input with a save check, as WhatsApp Web edits group info in place.
fn edit_field<'a>(
    mode: ThemeMode,
    edit: &'a InfoEdit,
    placeholder: &'static str,
) -> Element<'a, Message> {
    let p = palette(mode);
    let error = match edit.field {
        InfoField::Subject => checked_group_subject(&edit.draft).err(),
        InfoField::Description => None,
    };
    let submit = error
        .is_none()
        .then_some(Message::Groups(GroupAction::SaveInfo));
    let input = text_input(placeholder, &edit.draft)
        .id(GROUP_INFO_EDIT_ID)
        .on_input(|draft| Message::Groups(GroupAction::InfoDraft(draft)))
        .on_submit_maybe(submit.clone())
        .size(match edit.field {
            InfoField::Subject => typography::HERO_NAME,
            InfoField::Description => typography::MESSAGE_BODY,
        })
        .padding(Padding::from([spacing::SM, 0.0]))
        .style(styles::search_input_borderless(mode));
    let save = header_button(Icon::CheckSingle, p.text_secondary)
        .style(styles::icon_button(mode))
        .on_press_maybe(submit);
    let underline = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(2.0))
        .style(move |_theme| container::Style {
            background: Some(iced::Background::Color(p.accent)),
            ..Default::default()
        });
    let hint = error.map(|error| {
        text(error.hint())
            .size(typography::INFO_META)
            .color(p.danger)
    });
    column![
        row![input, save]
            .spacing(spacing::SM)
            .align_y(Alignment::Center),
        underline,
    ]
    .push(hint)
    .spacing(spacing::XS)
    .width(Length::Fill)
    .into()
}

fn edit_button<'a>(mode: ThemeMode, field: InfoField) -> Element<'a, Message> {
    header_button(Icon::Edit, palette(mode).text_secondary)
        .style(styles::icon_button(mode))
        .on_press(Message::Groups(GroupAction::EditInfo(field)))
        .into()
}

/// The hero title of a group the user may rename, or its rename field; `None` keeps the plain title.
pub fn subject_title<'a>(
    state: &'a AppState,
    details: &'a ChatDetails,
) -> Option<Element<'a, Message>> {
    let mode = state.theme_mode;
    if let Some(edit) = editing(state, details, InfoField::Subject) {
        return Some(edit_field(mode, edit, "Group subject"));
    }
    may_edit(state, details).then(|| {
        row![
            text(details.title.as_ref())
                .size(typography::HERO_NAME)
                .font(FONT_MEDIUM)
                .color(palette(mode).text_primary)
                .shaping(text::Shaping::Advanced),
            edit_button(mode, InfoField::Subject),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .into()
    })
}

pub fn description_section<'a>(
    state: &'a AppState,
    details: &'a ChatDetails,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let editable = may_edit(state, details);
    let description = details
        .about_or_description
        .as_deref()
        .filter(|text| !text.trim().is_empty());
    let body: Element<'a, Message> =
        match (editing(state, details, InfoField::Description), description) {
            (Some(edit), _) => edit_field(mode, edit, "Add group description"),
            (None, Some(description)) => {
                let body = text(description)
                    .size(typography::MESSAGE_BODY)
                    .line_height(typography::LINE_HEIGHT_BODY)
                    .color(p.text_primary)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Length::Fill);
                if editable {
                    row![body, edit_button(mode, InfoField::Description)]
                        .spacing(spacing::SM)
                        .align_y(Alignment::Start)
                        .into()
                } else {
                    body.into()
                }
            }
            (None, None) if editable => button(
                text("Add group description")
                    .size(typography::MESSAGE_BODY)
                    .color(p.accent),
            )
            .padding(0)
            .style(styles::text_link_button(mode))
            .on_press(Message::Groups(GroupAction::EditInfo(
                InfoField::Description,
            )))
            .into(),
            (None, None) => text("No group description")
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary)
                .into(),
        };
    container(
        column![
            text("Description")
                .size(typography::CONV_SUBTITLE)
                .color(p.text_secondary),
            body,
        ]
        .spacing(spacing::XS)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(Padding::from([14.0, spacing::XL]))
    .style(styles::info_drawer_section(mode))
    .into()
}

fn invite_action<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'static str,
    action: Option<Message>,
) -> Element<'a, Message> {
    let p = palette(mode);
    button(
        row![
            icon(kind, 22.0, p.text_secondary),
            text(label)
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary),
        ]
        .spacing(spacing::XL)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([spacing::LG, spacing::XL]))
    .style(styles::drawer_row_button(mode))
    .on_press_maybe(action)
    .into()
}

pub fn invite_drawer(state: &AppState) -> Element<'_, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let header = container(
        row![
            header_button(Icon::Back, p.text_secondary)
                .style(styles::icon_button(mode))
                .on_press(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo)),
            text("Invite to group via link")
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
    let link = state.active_invite_link();
    let approval = details.map(|details| state.group_controls(details).approval);
    let summary = row![
        avatar(mode, AvatarSubject::Group, None, INVITE_AVATAR),
        column![
            text(details.map_or("", |details| details.title.as_ref()))
                .size(typography::MESSAGE_BODY)
                .font(FONT_MEDIUM)
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced),
            text(link.map_or("Checking invite link", |link| link.as_ref()))
                .size(typography::CHAT_PREVIEW)
                .color(if link.is_some() {
                    p.accent
                } else {
                    p.text_secondary
                })
                .wrapping(text::Wrapping::Glyph),
        ]
        .spacing(spacing::XS)
        .width(Length::Fill),
    ]
    .spacing(spacing::LG)
    .align_y(Alignment::Center);
    let note = text(if approval == Some(true) {
        "Members need approval from an admin to join this group."
    } else {
        "Members do not need approval from an admin to join this group."
    })
    .size(typography::CHAT_PREVIEW)
    .color(p.text_secondary);
    let link_ready = link.is_some();
    let actions = column![
        invite_action(
            mode,
            Icon::Copy,
            "Copy link",
            link_ready.then_some(Message::Groups(GroupAction::CopyInviteLink)),
        ),
        invite_action(
            mode,
            Icon::Refresh,
            "Reset link",
            link_ready.then_some(Message::Groups(GroupAction::ResetInviteLink)),
        ),
    ];
    let demo_qr_view = state.demo_invite_qr_view();
    let prioritize_qr =
        state.is_narrow_single_pane() && demo_qr_view.is_some_and(|(_, payload)| payload.is_some());
    let mut demo_qr = demo_qr_view.map(|(ticket, payload)| {
        let title = if payload.is_some() {
            "Hide demo QR code"
        } else {
            "Show demo QR code"
        };
        container(
            column![
                button(title).on_press(Message::Groups(GroupAction::SetDemoInviteQr {
                    ticket: Arc::clone(ticket),
                    visible: payload.is_none(),
                })),
            ]
            .push(payload.map(|payload| {
                column![
                    pairing::local_inert_qr(payload, 185.0),
                    text("Demo only. This code cannot be used to join."),
                ]
                .spacing(spacing::SM)
                .align_x(Alignment::Center)
            }))
            .spacing(spacing::MD)
            .align_x(Alignment::Center),
        )
        .padding(spacing::MD)
        .center_x(Length::Fill)
        .style(styles::info_drawer_section(mode))
    });
    // On the smallest supported window, put the opened preview first so its
    // whole code and explanation are visible without scrolling past actions.
    let body = column![]
        .push(if prioritize_qr { demo_qr.take() } else { None })
        .push(
            container(column![summary, note].spacing(spacing::LG))
                .width(Length::Fill)
                .padding(Padding::from([spacing::XL, spacing::XL]))
                .style(styles::info_drawer_section(mode)),
        )
        .push(
            container(actions)
                .width(Length::Fill)
                .style(styles::info_drawer_section(mode)),
        )
        .push(demo_qr)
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
