use super::super::groups::tests::{group_commands, group_event, live, press, shows};
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent, MemberChange};
use crate::model::{ChatId, Popup, RightDrawerMode, ThemeMode};
use crate::state::demo_seed::{CHAT_CLARA, CHAT_LIAM, CHAT_MAYA, CHAT_OWEN, CHAT_RUST_CORE};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

fn rust_core_info(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    state
}

fn open_menu(state: &mut AppState, member: &str) {
    let _ = state.update(Message::TogglePopup(Popup::ParticipantMenu(Arc::from(
        member,
    ))));
}

fn member(state: &AppState, jid: &str) -> Option<(bool, String)> {
    let details = state.active_details.as_ref()?;
    details
        .participants
        .iter()
        .find(|member| member.jid.as_ref() == jid)
        .map(|member| (member.is_admin, details.subtitle.clone()))
}

#[test]
fn admins_get_the_actions_each_member_allows() {
    let mut state = rust_core_info("group-admin-menu");
    assert!(shows(&state, "Add member"));

    open_menu(&mut state, CHAT_OWEN);
    assert!(shows(&state, "Message Owen Brooks"));
    assert!(shows(&state, "Make group admin"));
    assert!(shows(&state, "Remove"));
    assert!(!shows(&state, "Dismiss as admin"));

    open_menu(&mut state, CHAT_MAYA);
    assert!(shows(&state, "Dismiss as admin"));
    assert!(!shows(&state, "Make group admin"));
}

#[test]
fn making_an_admin_asks_first_and_dismissing_does_not() {
    let mut state = rust_core_info("group-admin-promote");
    open_menu(&mut state, CHAT_OWEN);
    press(&mut state, "Make group admin");
    assert!(shows(
        &state,
        "Make Owen Brooks an admin for \"Rust Core Team\" group?"
    ));
    assert_eq!(member(&state, CHAT_OWEN).map(|m| m.0), Some(false));
    press(&mut state, "Make group admin");
    assert_eq!(member(&state, CHAT_OWEN).map(|m| m.0), Some(true));

    open_menu(&mut state, CHAT_MAYA);
    press(&mut state, "Dismiss as admin");
    assert!(state.groups.confirm.is_none());
    assert_eq!(member(&state, CHAT_MAYA).map(|m| m.0), Some(false));
}

#[test]
fn removing_a_member_is_confirmed_then_announced() {
    let mut state = rust_core_info("group-admin-remove");
    open_menu(&mut state, CHAT_LIAM);
    press(&mut state, "Remove");
    assert!(shows(
        &state,
        "Remove Liam O'Connor from \"Rust Core Team\" group?"
    ));
    press(&mut state, "Cancel");
    assert!(member(&state, CHAT_LIAM).is_some());

    open_menu(&mut state, CHAT_LIAM);
    press(&mut state, "Remove");
    press(&mut state, "Remove");
    assert!(member(&state, CHAT_LIAM).is_none());
    assert_eq!(
        member(&state, CHAT_OWEN).map(|m| m.1),
        Some("Group · 4 participants".to_string())
    );
    assert!(shows(&state, "You removed Liam O'Connor"));
}

#[test]
fn add_member_offers_only_people_outside_the_group_and_confirms() {
    let mut state = rust_core_info("group-admin-add");
    let _ = state.update(Message::Groups(
        super::super::groups::GroupAction::OpenAddMembers,
    ));
    let offered: Vec<String> = state
        .add_member_candidates()
        .iter()
        .map(|chat| chat.title.to_string())
        .collect();
    assert!(offered.contains(&"Clara Reyes".to_string()));
    assert!(!offered.contains(&"Maya Lin".to_string()));

    let _ = state.update(Message::Groups(
        super::super::groups::GroupAction::TogglePick(
            ChatId::from(CHAT_CLARA),
            Arc::from("Clara Reyes"),
        ),
    ));
    let _ = state.update(Message::Groups(
        super::super::groups::GroupAction::SubmitAddMembers,
    ));
    assert!(shows(
        &state,
        "Add Clara Reyes to \"Rust Core Team\" group?"
    ));
    let _ = state.update(Message::Groups(super::super::groups::GroupAction::Confirm));
    assert_eq!(member(&state, CHAT_CLARA).map(|m| m.0), Some(false));
    assert!(shows(&state, "You added Clara Reyes"));
}

#[test]
fn live_members_only_see_message_and_admins_send_changes() {
    let mut state = rust_core_info("group-admin-live");
    let commands = live(&mut state, "group-admin-live-backend");
    assert!(!shows(&state, "Add member"));
    open_menu(&mut state, CHAT_OWEN);
    assert!(shows(&state, "Message Owen Brooks"));
    assert!(!shows(&state, "Remove"));

    group_event(
        &mut state,
        GroupEvent::Controls {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            controls: GroupControls {
                i_am_admin: true,
                me: Some(Arc::from("15550100000@s.whatsapp.net")),
                ..GroupControls::default()
            },
        },
    );
    let _ = state.update(Message::ClosePopup);
    open_menu(&mut state, CHAT_OWEN);
    press(&mut state, "Remove");
    press(&mut state, "Remove");
    open_menu(&mut state, CHAT_MAYA);
    press(&mut state, "Dismiss as admin");

    let change = |member: &str, change| GroupCommand::ChangeMember {
        chat_id: ChatId::from(CHAT_RUST_CORE),
        member: ChatId::from(member),
        change,
    };
    assert_eq!(
        group_commands(&commands),
        [
            change(CHAT_OWEN, MemberChange::Remove),
            change(CHAT_MAYA, MemberChange::Demote),
        ]
    );
    assert!(member(&state, CHAT_OWEN).is_some());
}
