use super::super::groups::GroupAction;
use super::super::groups::tests::{group_commands, group_event, live, press, shows};
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent, IconError};
use crate::model::{ChatId, RightDrawerMode, ThemeMode};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::path::PathBuf;
use std::sync::Arc;

const SET: &str = "Group icon set";

fn rust_core_info(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    state
}

fn group(state: &mut AppState, action: GroupAction) {
    let _ = state.update(Message::Groups(action));
}

fn controls(state: &mut AppState, controls: GroupControls) {
    group_event(
        state,
        GroupEvent::Controls {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            controls,
        },
    );
}

fn member() -> GroupControls {
    GroupControls {
        me: Some(Arc::from("15550100000@s.whatsapp.net")),
        ..GroupControls::default()
    }
}

fn with_photo(state: &mut AppState) {
    let chat = state
        .chats
        .iter_mut()
        .find(|chat| chat.id.as_str() == CHAT_RUST_CORE)
        .expect("group row");
    chat.avatar_path = Some(PathBuf::from("/nowhere/icon.png"));
}

fn picked(state: &mut AppState) {
    group(
        state,
        GroupAction::IconPicked(
            ChatId::from(CHAT_RUST_CORE),
            Some(PathBuf::from("/nowhere/new.jpg")),
        ),
    );
}

fn answer(state: &mut AppState, removed: bool, result: Result<(), IconError>) {
    group_event(
        state,
        GroupEvent::IconAnswered {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            removed,
            result,
        },
    );
}

#[test]
fn only_those_who_may_edit_group_info_are_offered_the_photo_menu() {
    let mut state = rust_core_info("group-icon-rights");
    let commands = live(&mut state, "group-icon-rights-backend");
    assert!(!shows(&state, "Edit"));

    controls(&mut state, member());
    press(&mut state, "Edit");
    assert!(shows(&state, "Upload photo"));
    assert!(!shows(&state, "Remove photo"));
    assert!(!shows(&state, "View photo"));
    let _ = state.update(Message::ClosePopup);

    for refused in [
        GroupControls {
            locked: true,
            ..member()
        },
        GroupControls {
            i_am_admin: true,
            community_announcements: true,
            ..member()
        },
    ] {
        controls(&mut state, refused);
        assert!(!shows(&state, "Edit"));
        picked(&mut state);
    }
    assert!(group_commands(&commands).is_empty());
}

#[test]
fn a_picked_photo_is_sent_once_and_the_outcome_is_announced() {
    let mut state = rust_core_info("group-icon-set");
    let commands = live(&mut state, "group-icon-set-backend");
    controls(&mut state, member());

    picked(&mut state);
    picked(&mut state);
    assert_eq!(
        group_commands(&commands),
        [GroupCommand::SetIcon {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            path: Some(PathBuf::from("/nowhere/new.jpg")),
        }]
    );
    assert!(!shows(&state, "Edit"));

    answer(&mut state, false, Ok(()));
    assert_eq!(state.toast_error.as_deref(), Some(SET));
    assert!(shows(&state, "Edit"));

    picked(&mut state);
    answer(&mut state, false, Err(IconError::Failed));
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't set group icon.")
    );
    assert!(shows(&state, "Edit"));
}

#[test]
fn a_pick_for_a_group_no_longer_open_is_dropped() {
    let mut state = rust_core_info("group-icon-switched");
    let commands = live(&mut state, "group-icon-switched-backend");
    controls(&mut state, member());
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    let _ = group_commands(&commands);

    picked(&mut state);

    assert!(group_commands(&commands).is_empty());
}

#[test]
fn removing_the_icon_is_confirmed_and_needs_the_right_at_that_moment() {
    let mut state = rust_core_info("group-icon-remove");
    let commands = live(&mut state, "group-icon-remove-backend");
    controls(&mut state, member());
    with_photo(&mut state);

    press(&mut state, "Edit");
    press(&mut state, "Remove photo");
    assert!(shows(&state, "Remove this group's icon?"));
    assert!(group_commands(&commands).is_empty());
    controls(
        &mut state,
        GroupControls {
            locked: true,
            ..member()
        },
    );
    group(&mut state, GroupAction::Confirm);
    assert!(group_commands(&commands).is_empty());

    controls(&mut state, member());
    press(&mut state, "Edit");
    press(&mut state, "Remove photo");
    press(&mut state, "Remove");
    assert_eq!(
        group_commands(&commands),
        [GroupCommand::SetIcon {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            path: None,
        }]
    );
    answer(&mut state, true, Ok(()));
    assert_eq!(state.toast_error.as_deref(), Some("Group icon removed"));
}

#[test]
fn demo_groups_take_and_drop_the_icon_locally() {
    let mut state = rust_core_info("group-icon-demo");

    picked(&mut state);
    let icon = |state: &AppState| {
        state
            .active_chat()
            .and_then(|chat| chat.avatar_path.clone())
    };
    assert_eq!(icon(&state), Some(PathBuf::from("/nowhere/new.jpg")));
    assert!(shows(&state, "You changed this group's icon"));

    group(&mut state, GroupAction::RemoveIcon);
    group(&mut state, GroupAction::Confirm);
    assert_eq!(icon(&state), None);
    assert!(shows(&state, "You deleted this group's icon"));
}
