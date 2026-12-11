//! Member tags in group info and the dialog that edits your own.

use super::menus::{self, MenuEntry};
use super::overlays::{dialog_header, modal, pill_button};
use super::popover::{Anchor, popover};
use crate::backend::api::{MEMBER_LABEL_MAX_CHARS, has_unsupported_label_char};
use crate::model::{ChatDetails, GroupParticipantInfo, Popup};
use crate::state::groups::GroupAction;
use crate::state::member_labels::LabelDraft;
use crate::state::{AppState, Message};
use crate::theme::{Icon, palette, spacing, styles, typography};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Element, Length, Padding};
use std::sync::Arc;

const DIALOG_WIDTH: f32 = 420.0;
/// Lines a tag up under the name of a participant row.
const ROW_INDENT: f32 = 36.0 + spacing::MD + spacing::XS;

fn label_line<'a>(label: &'a str, color: iced::Color) -> iced::widget::Text<'a> {
    text(label)
        .size(typography::CHAT_TIME)
        .color(color)
        .shaping(text::Shaping::Advanced)
}

fn indented<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(Padding::default().left(ROW_INDENT).bottom(spacing::XS))
        .into()
}

/// The member row with their tag under it. Your own row offers to add a tag, or to edit
/// the one it has.
pub(super) fn tagged_row<'a>(
    state: &'a AppState,
    details: &'a ChatDetails,
    member: &'a GroupParticipantInfo,
    entry: Element<'a, Message>,
) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let label = state.member_label(&details.chat_id, &member.jid);
    let own = state.group_controls(details).me.as_ref() == Some(&member.jid);
    if !own {
        return column![entry]
            .push(label.map(|label| indented(label_line(label, p.text_secondary))))
            .into();
    }
    let Some(label) = label else {
        let add = button(label_line("Add member tag", p.accent))
            .padding(0)
            .style(button::text)
            .on_press(Message::Groups(GroupAction::EditMemberLabel));
        return column![entry, indented(add)].into();
    };
    let menu = Popup::ParticipantMenu(Arc::clone(&member.jid));
    let open = state.popup == menu;
    let entries = || {
        vec![MenuEntry::new(
            Icon::Edit,
            "Edit member tag",
            Message::Groups(GroupAction::EditMemberLabel),
        )]
    };
    popover(
        button(column![
            entry,
            indented(label_line(label, p.text_secondary))
        ])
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

pub(super) fn dialog<'a>(state: &'a AppState, draft: &'a LabelDraft) -> Element<'a, Message> {
    let mode = state.theme_mode;
    let p = palette(mode);
    let editing = state
        .active_group_details()
        .and_then(|details| {
            let me = state.group_controls(details).me?;
            state.member_label(&details.chat_id, &me)
        })
        .is_some();
    let title = if editing {
        "Edit member tag"
    } else {
        "Add member tag"
    };
    let savable = state.member_label_savable(draft);
    let input = text_input("", &draft.text)
        .on_input(|text| {
            let capped = text.chars().take(MEMBER_LABEL_MAX_CHARS).collect();
            Message::Groups(GroupAction::MemberLabelDraft(capped))
        })
        .on_submit(Message::Groups(GroupAction::SaveMemberLabel))
        .size(typography::MESSAGE_BODY)
        .padding(spacing::SM);
    let unsupported = has_unsupported_label_char(&draft.text).then(|| {
        text("Tag includes an unsupported character.")
            .size(typography::CHAT_TIME)
            .color(p.danger)
    });
    let delete = editing.then(|| {
        pill_button("Delete")
            .style(styles::secondary_pill_button(mode))
            .on_press(Message::Groups(GroupAction::DeleteMemberLabel))
    });
    let buttons = row![]
        .push(delete)
        .push(space::horizontal())
        .push(
            pill_button("Cancel")
                .style(styles::secondary_pill_button(mode))
                .on_press(Message::Groups(GroupAction::CloseMemberLabel)),
        )
        .push(
            pill_button("Save")
                .style(styles::primary_pill_button(mode))
                .on_press_maybe(savable.then_some(Message::Groups(GroupAction::SaveMemberLabel))),
        )
        .spacing(spacing::SM)
        .width(Length::Fill);
    let body = column![
        text(
            "Share more about yourself or your role with this group. All group members and \
             anyone who joins can see your tag."
        )
        .size(typography::CHAT_PREVIEW)
        .color(p.text_secondary),
        input,
    ]
    .push(unsupported)
    .push(buttons)
    .spacing(spacing::MD);
    modal(
        mode,
        DIALOG_WIDTH,
        column![
            dialog_header(mode, title, Message::Groups(GroupAction::CloseMemberLabel)),
            body,
        ]
        .spacing(spacing::MD),
    )
}
