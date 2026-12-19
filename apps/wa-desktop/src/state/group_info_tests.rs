use super::super::groups::GroupAction;
use super::super::groups::tests::{group_commands, group_event, live, press, shows};
use super::InfoField;
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent};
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

fn edit(state: &mut AppState, field: InfoField, draft: &str) {
    group(state, GroupAction::EditInfo(field));
    group(state, GroupAction::InfoDraft(draft.to_string()));
    group(state, GroupAction::SaveInfo);
}

fn controls(state: &mut AppState, i_am_admin: bool, locked: bool) {
    group_event(
        state,
        GroupEvent::Controls {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            controls: GroupControls {
                i_am_admin,
                locked,
                me: Some(Arc::from("15550100000@s.whatsapp.net")),
                ..GroupControls::default()
            },
        },
    );
}

fn title(state: &AppState) -> Option<String> {
    state
        .active_group_details()
        .map(|details| details.title.to_string())
}

#[test]
fn renaming_refuses_an_empty_subject_and_announces_the_new_name() {
    let mut state = rust_core_info("group-info-rename");
    edit(&mut state, InfoField::Subject, "   ");
    assert!(shows(&state, "Group subject can't be empty"));
    assert_eq!(title(&state).as_deref(), Some("Rust Core Team"));

    group(&mut state, GroupAction::InfoDraft("Rust Core".to_string()));
    group(&mut state, GroupAction::SaveInfo);
    assert_eq!(title(&state).as_deref(), Some("Rust Core"));
    assert!(state.groups.editing.is_none());
    assert!(
        state
            .chats
            .iter()
            .any(|chat| chat.id.as_str() == CHAT_RUST_CORE && chat.title.as_ref() == "Rust Core")
    );
    assert!(shows(&state, "You changed the group name to \"Rust Core\""));
}

#[test]
fn clearing_the_description_offers_to_add_one_again() {
    let mut state = rust_core_info("group-info-description");
    edit(&mut state, InfoField::Description, "");
    assert_eq!(
        state
            .active_group_details()
            .map(|details| details.about_or_description.clone()),
        Some(None)
    );
    assert!(shows(&state, "You changed the group description"));

    press(&mut state, "Add group description");
    group(
        &mut state,
        GroupAction::InfoDraft("Weekly sync notes".to_string()),
    );
    group(&mut state, GroupAction::SaveInfo);
    assert!(shows(&state, "Weekly sync notes"));
}

#[test]
fn locked_info_is_only_editable_by_admins_and_live_edits_go_to_the_server() {
    let mut state = rust_core_info("group-info-live");
    let commands = live(&mut state, "group-info-live-backend");
    controls(&mut state, false, true);
    group(&mut state, GroupAction::EditInfo(InfoField::Subject));
    assert!(state.groups.editing.is_none());

    controls(&mut state, false, false);
    edit(&mut state, InfoField::Subject, " Rust Core ");
    edit(&mut state, InfoField::Description, "");
    edit(&mut state, InfoField::Subject, "Rust Core Team");
    let chat_id = ChatId::from(CHAT_RUST_CORE);
    assert_eq!(
        group_commands(&commands),
        [
            GroupCommand::SetSubject {
                chat_id: chat_id.clone(),
                subject: "Rust Core".to_string(),
            },
            GroupCommand::SetDescription {
                chat_id,
                description: None,
            },
        ]
    );
}

#[test]
fn demo_invite_link_copies_and_changes_after_a_confirmed_reset() {
    let mut state = rust_core_info("group-info-invite");
    assert!(shows(&state, "Invite to group via link"));
    group(&mut state, GroupAction::OpenInvite);
    assert_eq!(state.right_drawer, RightDrawerMode::GroupInvite);
    let first = state.active_invite_link().cloned().expect("link");
    assert!(first.starts_with("https://chat.whatsapp.com/"));
    assert!(shows(&state, &first));

    press(&mut state, "Copy link");
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Link copied to clipboard.")
    );

    group(&mut state, GroupAction::ResetInviteLink);
    assert!(shows(&state, "Reset invite link for \"Rust Core Team\"?"));
    assert_eq!(state.active_invite_link(), Some(&first));
    group(&mut state, GroupAction::Confirm);
    let second = state.active_invite_link().cloned().expect("new link");
    assert_ne!(second, first);
    assert_eq!(
        state.toast_error.as_deref(),
        Some("The previous invite link is now reset and a new invite link has been created.")
    );
}

#[test]
fn live_invite_link_is_admin_only_and_fetched_from_the_server() {
    let mut state = rust_core_info("group-info-invite-live");
    let commands = live(&mut state, "group-info-invite-live-backend");
    controls(&mut state, false, false);
    assert!(!shows(&state, "Invite to group via link"));
    group(&mut state, GroupAction::OpenInvite);
    assert_ne!(state.right_drawer, RightDrawerMode::GroupInvite);

    controls(&mut state, true, false);
    assert!(shows(&state, "Invite to group via link"));
    group(&mut state, GroupAction::OpenInvite);
    assert!(shows(&state, "Checking invite link"));
    let chat_id = ChatId::from(CHAT_RUST_CORE);
    let link = |code: &str, reset| GroupEvent::InviteLink {
        chat_id: chat_id.clone(),
        link: Arc::from(format!("https://chat.whatsapp.com/{code}")),
        reset,
    };
    group_event(&mut state, link("AbCdEfGhIjKl", false));
    assert!(shows(&state, "https://chat.whatsapp.com/AbCdEfGhIjKl"));

    group(&mut state, GroupAction::ResetInviteLink);
    group(&mut state, GroupAction::Confirm);
    group_event(&mut state, link("MnOpQrStUvWx", true));
    assert!(shows(&state, "https://chat.whatsapp.com/MnOpQrStUvWx"));
    assert_eq!(
        group_commands(&commands),
        [
            GroupCommand::InviteLink {
                chat_id: chat_id.clone(),
                reset: false,
            },
            GroupCommand::InviteLink {
                chat_id,
                reset: true,
            },
        ]
    );
}

#[test]
fn overlong_renamed_group_subject_stays_editable_until_corrected() {
    for corrected_len in [99, 100] {
        assert_renamed_group_subject_limit(corrected_len);
    }
}

fn assert_renamed_group_subject_limit(corrected_len: usize) {
    let label = format!("group-info-subject-limit-{corrected_len}");
    let mut state = rust_core_info(&label);
    let commands = live(&mut state, &format!("{label}-backend"));
    controls(&mut state, true, false);
    let corrected = "x".repeat(corrected_len);
    let padded = format!("  {corrected}  ");
    let overlong = format!("  {}  ", "x".repeat(101));
    edit(&mut state, InfoField::Subject, &overlong);

    assert!(group_commands(&commands).is_empty());
    let draft = state
        .groups
        .editing
        .as_ref()
        .expect("the editor should remain");
    assert_eq!(draft.field, InfoField::Subject);
    assert_eq!(draft.draft, overlong);

    group(&mut state, GroupAction::InfoDraft(padded));
    group(&mut state, GroupAction::SaveInfo);
    group(&mut state, GroupAction::SaveInfo);
    assert_eq!(
        group_commands(&commands),
        [GroupCommand::SetSubject {
            chat_id: ChatId::from(CHAT_RUST_CORE),
            subject: corrected,
        }]
    );
    assert!(state.groups.editing.is_none());
}
