use super::super::groups::GroupAction;
use super::super::groups::tests::{group_commands, group_event, live, shows};
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent, GroupSetting};
use crate::model::{ChatId, RightDrawerMode, ThemeMode};
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

fn rust_core_info(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    state
}

fn group(state: &mut AppState, action: GroupAction) {
    let _ = state.update(Message::Groups(action));
}

fn current(state: &AppState) -> GroupControls {
    state
        .active_group_details()
        .map(|details| state.group_controls(details))
        .expect("group details")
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

#[test]
fn demo_admin_switches_permissions_and_each_change_is_announced_once() {
    let mut state = rust_core_info("group-permissions-demo");
    assert!(shows(&state, "Group permissions"));
    group(&mut state, GroupAction::OpenPermissions);
    assert_eq!(state.right_drawer, RightDrawerMode::GroupPermissions);
    assert!(shows(&state, "Members can:"));

    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::EditInfo, false),
    );
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::EditInfo, false),
    );
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::SendMessages, false),
    );
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::ApproveMembers, true),
    );
    let after = current(&state);
    assert!(after.locked && after.announce && after.approval);
    assert!(after.i_am_admin);

    let notices = state
        .messages
        .iter()
        .filter(|message| {
            matches!(&message.content, crate::model::MessageContent::System(text)
                if text == "You changed the settings so only admins can edit the group settings")
        })
        .count();
    assert_eq!(notices, 1);
    assert!(shows(
        &state,
        "You allowed only admins to send messages to this group"
    ));
    assert!(shows(
        &state,
        "You turned on admin approval to join this group"
    ));

    group(&mut state, GroupAction::OpenInvite);
    assert!(shows(
        &state,
        "Members need approval from an admin to join this group."
    ));
}

#[test]
fn live_permissions_are_admin_only_and_sent_to_the_server() {
    let mut state = rust_core_info("group-permissions-live");
    let commands = live(&mut state, "group-permissions-live-backend");
    let member = GroupControls {
        me: Some(Arc::from("15550100000@s.whatsapp.net")),
        ..GroupControls::default()
    };
    controls(&mut state, member.clone());
    assert!(!shows(&state, "Group permissions"));
    group(&mut state, GroupAction::OpenPermissions);
    assert_ne!(state.right_drawer, RightDrawerMode::GroupPermissions);
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::AddMembers, true),
    );
    assert!(!current(&state).members_can_add);

    let admin = GroupControls {
        i_am_admin: true,
        ..member
    };
    controls(&mut state, admin.clone());
    group(&mut state, GroupAction::OpenPermissions);
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::AddMembers, true),
    );
    assert!(current(&state).members_can_add);
    assert_eq!(
        group_commands(&commands),
        [GroupCommand::SetSetting {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            setting: GroupSetting::AddMembers,
            on: true,
        }]
    );

    controls(&mut state, admin);
    assert!(!current(&state).members_can_add);
}

#[test]
fn refused_setting_returns_to_its_old_value_without_a_metadata_refresh() {
    let mut state = rust_core_info("group-permissions-refused");
    let _commands = live(&mut state, "group-permissions-refused-backend");
    let admin = GroupControls {
        i_am_admin: true,
        me: Some(Arc::from("15550100000@s.whatsapp.net")),
        locked: true,
        ..GroupControls::default()
    };
    controls(&mut state, admin.clone());
    group(&mut state, GroupAction::OpenPermissions);
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::SendMessages, false),
    );
    assert!(current(&state).announce);

    group_event(
        &mut state,
        GroupEvent::SettingAnswered {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            setting: GroupSetting::SendMessages,
            on: false,
            applied: false,
        },
    );
    assert_eq!(current(&state), admin);

    let refreshed = GroupControls {
        announce: true,
        ..admin
    };
    controls(&mut state, refreshed.clone());
    assert_eq!(current(&state), refreshed);
}

#[test]
fn a_switch_waits_for_the_answer_so_two_quick_refused_toggles_keep_the_server_value() {
    let mut state = rust_core_info("group-permissions-quick");
    let commands = live(&mut state, "group-permissions-quick-backend");
    let admin = GroupControls {
        i_am_admin: true,
        me: Some(Arc::from("15550100000@s.whatsapp.net")),
        ..GroupControls::default()
    };
    controls(&mut state, admin.clone());
    group(&mut state, GroupAction::OpenPermissions);
    let refused = |on| GroupEvent::SettingAnswered {
        chat_id: ChatId::from(CHAT_RUST_CORE),
        setting: GroupSetting::SendMessages,
        on,
        applied: false,
    };
    let toggles = |commands| group_commands(commands).len();

    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::SendMessages, false),
    );
    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::SendMessages, true),
    );
    assert!(current(&state).announce);
    assert_eq!(toggles(&commands), 1);

    group_event(&mut state, refused(false));
    group_event(&mut state, refused(true));
    assert_eq!(current(&state), admin);

    group(
        &mut state,
        GroupAction::SetSetting(GroupSetting::SendMessages, false),
    );
    assert_eq!(toggles(&commands), 1);
}

#[test]
fn a_closed_command_queue_leaves_the_switch_unchanged_and_retryable() {
    let mut state = rust_core_info("group-permissions-closed");
    let commands = live(&mut state, "group-permissions-closed-backend");
    let admin = GroupControls {
        i_am_admin: true,
        ..GroupControls::default()
    };
    controls(&mut state, admin.clone());
    assert!(commands.close());
    let chat = ChatId::from(CHAT_RUST_CORE);
    let setting = GroupSetting::SendMessages;

    group(&mut state, GroupAction::SetSetting(setting, false));
    assert_eq!(current(&state), admin);
    assert!(!state.group_setting_pending(&chat, setting));
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't send the group setting change. Try again.")
    );

    let commands = live(&mut state, "group-permissions-retry-backend");
    group(&mut state, GroupAction::SetSetting(setting, false));
    assert!(current(&state).announce);
    assert!(state.group_setting_pending(&chat, setting));
    assert_eq!(
        group_commands(&commands),
        [GroupCommand::SetSetting {
            chat_id: chat,
            setting,
            on: false,
        }]
    );
}

#[test]
fn a_full_command_queue_leaves_the_switch_unchanged_until_retry() {
    use crate::model::BackendCommand;

    let mut state = rust_core_info("group-permissions-full");
    let commands = live(&mut state, "group-permissions-full-backend");
    let admin = GroupControls {
        i_am_admin: true,
        ..GroupControls::default()
    };
    controls(&mut state, admin.clone());
    let backend = state.backend.as_ref().expect("backend");
    for _ in 0..commands.capacity().expect("bounded queue") {
        assert!(backend.try_send(BackendCommand::StartSession));
    }
    assert!(commands.is_full());
    let chat = ChatId::from(CHAT_RUST_CORE);
    let setting = GroupSetting::SendMessages;

    group(&mut state, GroupAction::SetSetting(setting, false));
    assert_eq!(current(&state), admin);
    assert!(!state.group_setting_pending(&chat, setting));
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't send the group setting change. Try again.")
    );

    assert!(group_commands(&commands).is_empty());
    group(&mut state, GroupAction::SetSetting(setting, false));
    assert!(current(&state).announce);
    assert!(state.group_setting_pending(&chat, setting));
    assert_eq!(
        group_commands(&commands),
        [GroupCommand::SetSetting {
            chat_id: chat,
            setting,
            on: false,
        }]
    );
}
