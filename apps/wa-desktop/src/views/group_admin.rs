//! Group admin surfaces of the info drawer: member rows with their menu, Add member and the
//! confirmations WhatsApp Web shows before changing who is in a group.

use super::member_picker::{self, PickerScreen};
use super::menus::{self, MenuEntry};
use super::overlays::{dialog_header, modal, pill_button};
use super::popover::{Anchor, popover};
use crate::backend::api::MemberChange;
use crate::model::{ChatDetails, ChatId, GroupParticipantInfo, Popup, ThemeMode};
use crate::state::group_members::{can_add_members, member_change_allowed};
use crate::state::groups::{GroupAction, GroupConfirm};
use crate::state::{AppState, Message};
use crate::theme::{Icon, icon, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length, Padding};
use std::sync::Arc;

const DIALOG_WIDTH: f32 = 420.0;
const PICKER_HEIGHT: f32 = 560.0;

fn drawer_action<'a>(
    mode: ThemeMode,
    kind: Icon,
    label: &'static str,
    action: Message,
) -> Element<'a, Message> {
    let p = palette(mode);
    button(
        row![
            container(icon(kind, 20.0, p.on_accent))
                .width(Length::Fixed(36.0))
                .height(Length::Fixed(36.0))
                .center_x(Length::Fixed(36.0))
                .center_y(Length::Fixed(36.0))
                .style(move |_theme| container::Style {
                    background: Some(iced::Background::Color(p.accent)),
                    border: iced::border::rounded(18.0),
                    ..Default::default()
                }),
            text(label)
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary),
        ]
        .spacing(spacing::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6.0, spacing::XS]))
    .style(styles::drawer_row_button(mode))
    .on_press(action)
    .into()
}

/// The rows WhatsApp Web lists above the members when this account may add or invite people.
pub(super) fn member_actions<'a>(
    state: &'a AppState,
    details: &'a ChatDetails,
) -> Option<Element<'a, Message>> {
    let mode = state.theme_mode;
    let controls = state.group_controls(details);
    let add = can_add_members(&controls).then(|| {
        drawer_action(
            mode,
            Icon::Plus,
            "Add member",
            Message::Groups(GroupAction::OpenAddMembers),
        )
    });
    let invite = controls.i_am_admin.then(|| {
        drawer_action(
            mode,
            Icon::InviteLink,
            "Invite to group via link",
            Message::Groups(GroupAction::OpenInvite),
        )
    });
    let pending = super::group_requests::entry_row(state, details);
    (add.is_some() || invite.is_some())
        .then(|| column![].push(add).push(invite).push(pending).into())
}

/// A member row that opens WhatsApp Web's participant menu, offering only what this account may do.
pub(super) fn member_row<'a>(
    state: &'a AppState,
    details: &'a ChatDetails,
    member: &'a GroupParticipantInfo,
    row: Element<'a, Message>,
) -> Element<'a, Message> {
    let controls = state.group_controls(details);
    if controls.me.as_ref() == Some(&member.jid) {
        return row;
    }
    let mode = state.theme_mode;
    let menu = Popup::ParticipantMenu(Arc::clone(&member.jid));
    let open = state.popup == menu;
    let change = |change: MemberChange| {
        Message::Groups(GroupAction::ChangeMember(Arc::clone(&member.jid), change))
    };
    let entries = || {
        let message = MenuEntry::new(
            Icon::Chats,
            format!("Message {}", member.display_name),
            Message::StartChat(
                ChatId::new(member.jid.to_string()),
                Arc::clone(&member.display_name),
            ),
        );
        let admin = [
            (MemberChange::Promote, Icon::Person, "Make group admin"),
            (MemberChange::Demote, Icon::Person, "Dismiss as admin"),
            (MemberChange::Remove, Icon::Close, "Remove"),
        ]
        .into_iter()
        .filter(|(kind, ..)| member_change_allowed(&controls, member, *kind))
        .map(|(kind, glyph, label)| {
            let entry = MenuEntry::new(glyph, label, change(kind));
            if kind == MemberChange::Remove {
                entry.danger()
            } else {
                entry
            }
        });
        std::iter::once(message).chain(admin).collect()
    };
    popover(
        button(row)
            .width(Length::Fill)
            .padding(0)
            .style(styles::drawer_row_button(mode))
            .on_press(Message::TogglePopup(menu)),
        open.then(|| menus::menu_panel(mode, entries(), state.motion.menu())),
        Anchor::Cursor,
        menus::MENU_WIDTH,
    )
    .reveal(state.motion.menu())
    .into()
}

pub(super) fn dialog(state: &AppState) -> Option<Element<'_, Message>> {
    if let Some(confirm) = &state.groups.confirm {
        return Some(confirm_dialog(state, confirm));
    }
    if let Some(draft) = &state.groups.label_draft {
        return Some(super::member_labels::dialog(state, draft));
    }
    let adding = state
        .groups
        .add_members
        .as_ref()
        .filter(|adding| state.active_chat_id.as_ref() == Some(&adding.chat_id))?;
    let picker = member_picker::view(
        state,
        PickerScreen {
            header: dialog_header(
                state.theme_mode,
                "Add member",
                Message::Groups(GroupAction::CloseAddMembers),
            ),
            picker: &adding.picker,
            people: state.add_member_candidates(),
            next: (
                Icon::CheckSingle,
                Message::Groups(GroupAction::SubmitAddMembers),
            ),
        },
    );
    Some(modal(
        state.theme_mode,
        DIALOG_WIDTH,
        container(picker).height(Length::Fixed(PICKER_HEIGHT)),
    ))
}

fn group_subject(state: &AppState, chat_id: &ChatId) -> Arc<str> {
    state
        .active_group_details()
        .filter(|details| &details.chat_id == chat_id)
        .map(|details| Arc::clone(&details.title))
        .or_else(|| {
            state
                .chats
                .iter()
                .find(|chat| &chat.id == chat_id)
                .map(|chat| Arc::clone(&chat.title))
        })
        .unwrap_or_else(|| Arc::from(""))
}

fn confirm_dialog<'a>(state: &AppState, confirm: &GroupConfirm) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let (question, detail, action) = match confirm {
        GroupConfirm::Add { chat_id, members } => {
            let names = members
                .iter()
                .map(|member| member.name.as_ref())
                .collect::<Vec<_>>()
                .join(", ");
            let label = if members.len() == 1 {
                "Add member"
            } else {
                "Add members"
            };
            (
                format!(
                    "Add {names} to \"{}\" group?",
                    group_subject(state, chat_id)
                ),
                None,
                label,
            )
        }
        GroupConfirm::Change {
            chat_id,
            name,
            change,
            ..
        } => {
            let subject = group_subject(state, chat_id);
            match change {
                MemberChange::Remove => (
                    format!("Remove {name} from \"{subject}\" group?"),
                    None,
                    "Remove",
                ),
                MemberChange::Promote | MemberChange::Demote => (
                    format!("Make {name} an admin for \"{subject}\" group?"),
                    None,
                    "Make group admin",
                ),
            }
        }
        GroupConfirm::RemoveIcon { .. } => {
            ("Remove this group's icon?".to_string(), None, "Remove")
        }
        GroupConfirm::DeleteLabel { .. } => (
            "Delete member tag?".to_string(),
            Some("Your member tag will no longer appear in this group and will be deleted."),
            "Delete",
        ),
        GroupConfirm::ResetInvite { chat_id } => (
            format!(
                "Reset invite link for \"{}\"?",
                group_subject(state, chat_id)
            ),
            Some("No one will be able to use the current link to join this group."),
            "Reset link",
        ),
    };
    let buttons = row![
        space::horizontal(),
        pill_button("Cancel")
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::Groups(GroupAction::CancelConfirm)),
        pill_button(action)
            .style(styles::primary_pill_button(mode))
            .on_press(Message::Groups(GroupAction::Confirm)),
    ]
    .spacing(spacing::SM)
    .width(Length::Fill);
    modal(
        mode,
        DIALOG_WIDTH,
        column![
            text(question)
                .size(typography::MESSAGE_BODY)
                .color(p.text_primary)
                .shaping(text::Shaping::Advanced),
        ]
        .push(detail.map(|detail| {
            text(detail)
                .size(typography::CHAT_PREVIEW)
                .color(p.text_secondary)
        }))
        .push(buttons)
        .spacing(spacing::XL),
    )
}
