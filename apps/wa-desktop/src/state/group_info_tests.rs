use super::super::groups::GroupAction;
use super::super::groups::tests::{group_commands, group_event, live, press, shows};
use super::InfoField;
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent};
use crate::model::{AuthState, BackendEvent, ChatId, RightDrawerMode, ThemeMode};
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
    assert!(first.starts_with(super::DEMO_INVITE_PREFIX));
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

const SHOW_DEMO_QR: &str = "Show demo QR code";
const HIDE_DEMO_QR: &str = "Hide demo QR code";
const INERT_DEMO_QR: &str = "Demo only. This code cannot be used to join.";

fn offline_demo_invite(label: &str) -> AppState {
    let mut state = rust_core_info(label);
    state
        .motion
        .apply(crate::state::motion::MotionAction::SetReduced(true));
    group(&mut state, GroupAction::OpenInvite);
    assert_eq!(state.right_drawer, RightDrawerMode::GroupInvite);
    state
}

fn pending_demo_qr_click(state: &AppState, visible: bool) -> GroupAction {
    let (ticket, _) = state.demo_invite_qr_view().expect("eligible demo QR");
    GroupAction::SetDemoInviteQr {
        ticket: Arc::clone(ticket),
        visible,
    }
}

fn displayed_demo_qr(state: &AppState) -> Option<&str> {
    state.demo_invite_qr_view().and_then(|(_, payload)| payload)
}

#[test]
fn demo_invite_qr_renders_only_after_show_and_drops_stale_click_after_hide() {
    let mut state = offline_demo_invite("demo-invite-qr-visible");
    assert!(shows(&state, SHOW_DEMO_QR));
    assert!(!shows(&state, INERT_DEMO_QR));
    let replay = pending_demo_qr_click(&state, true);
    press(&mut state, SHOW_DEMO_QR);
    let expected = state.active_invite_link().unwrap().as_ref();
    assert_eq!(displayed_demo_qr(&state), Some(expected));
    assert!(shows(&state, INERT_DEMO_QR));
    let mut simulator = iced_test::simulator(crate::views::root(&state));
    simulator
        .snapshot(&state.theme())
        .expect("draw inert drawer QR");
    drop(simulator);
    press(&mut state, HIDE_DEMO_QR);
    group(&mut state, replay);
    assert_eq!(displayed_demo_qr(&state), None);
    assert!(!shows(&state, INERT_DEMO_QR));
    assert!(state.backend.is_none());
    assert!(state.toast_error.is_none());
}

#[test]
fn demo_invite_qr_requires_a_fresh_click_after_link_replacement_and_drawer_exit() {
    let mut state = offline_demo_invite("demo-invite-qr-link-context");
    let stale_link = pending_demo_qr_click(&state, true);
    let original = state
        .active_invite_link()
        .cloned()
        .expect("initial demo link");
    // A confirmed reset is entirely local in this demo fixture.
    group(&mut state, GroupAction::ResetInviteLink);
    group(&mut state, GroupAction::Confirm);
    let replacement = state.active_invite_link().cloned().expect("new demo link");
    assert_ne!(replacement, original);
    group(&mut state, stale_link);
    assert_eq!(displayed_demo_qr(&state), None);
    let stale_drawer = pending_demo_qr_click(&state, true);
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    group(&mut state, GroupAction::OpenInvite);
    group(&mut state, stale_drawer);
    assert_eq!(displayed_demo_qr(&state), None);
    press(&mut state, SHOW_DEMO_QR);
    assert_eq!(displayed_demo_qr(&state), Some(replacement.as_ref()));
    let _ = state.update(Message::SelectChat(ChatId::from(
        crate::state::demo_seed::CHAT_MAYA,
    )));
    assert!(state.demo_invite_qr_view().is_none());
}

#[test]
fn demo_invite_qr_hides_on_admin_revoke_and_keeps_old_click_invalid_after_regrant() {
    let mut state = offline_demo_invite("demo-invite-qr-admin");
    let stale = pending_demo_qr_click(&state, true);
    let set_role = |state: &mut AppState, is_admin| {
        state.edit_demo_group(&ChatId::from(CHAT_RUST_CORE), |details| {
            details
                .participants
                .iter_mut()
                .find(|member| member.jid.as_ref() == crate::state::demo_seed::DEMO_SELF_JID)
                .expect("demo owner")
                .is_admin = is_admin;
        });
        group(state, GroupAction::CancelConfirm);
    };
    set_role(&mut state, false);
    assert!(state.demo_invite_qr_view().is_none());
    assert!(!shows(&state, INERT_DEMO_QR));
    set_role(&mut state, true);
    group(&mut state, stale);
    assert_eq!(displayed_demo_qr(&state), None);
    assert!(shows(&state, SHOW_DEMO_QR));
    press(&mut state, SHOW_DEMO_QR);
    assert!(shows(&state, INERT_DEMO_QR));
    set_role(&mut state, false);
    assert!(!shows(&state, INERT_DEMO_QR));
}

#[test]
fn demo_invite_qr_never_connects_when_mock_live_backend_is_present() {
    let mut state = offline_demo_invite("demo-invite-qr-mock-backend");
    let stale = pending_demo_qr_click(&state, true);
    let commands = live(&mut state, "demo-invite-qr-mock-receiver");
    controls(&mut state, true, false);
    group(&mut state, stale);
    assert!(state.demo_invite_qr_view().is_none());
    assert!(!shows(&state, SHOW_DEMO_QR));
    assert!(commands.is_empty());
}

fn set_demo_qr_auth(state: &mut AppState, auth: AuthState) {
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        auth,
    ))));
}

#[test]
fn demo_invite_qr_requires_the_fixture_owner_and_rejects_old_click_after_owner_change() {
    let mut state = offline_demo_invite("demo-invite-qr-owner");
    let original_auth = state.auth.clone();
    let other_auth = AuthState::Connected {
        self_jid: Arc::from("15550109999@s.whatsapp.net"),
        self_name: "Synthetic other".into(),
        self_about: String::new(),
    };
    let stale = pending_demo_qr_click(&state, true);

    set_demo_qr_auth(&mut state, other_auth.clone());
    assert!(state.demo_invite_qr_view().is_none());
    assert!(!shows(&state, SHOW_DEMO_QR));
    group(&mut state, stale.clone());
    assert!(state.demo_invite_qr_view().is_none());

    set_demo_qr_auth(&mut state, original_auth.clone());
    group(&mut state, stale);
    assert_eq!(displayed_demo_qr(&state), None);
    assert!(shows(&state, SHOW_DEMO_QR));
    press(&mut state, SHOW_DEMO_QR);
    assert!(displayed_demo_qr(&state).is_some());

    set_demo_qr_auth(&mut state, other_auth);
    assert!(state.demo_invite_qr_view().is_none());
    assert!(!shows(&state, INERT_DEMO_QR));
    set_demo_qr_auth(&mut state, original_auth);
    assert!(shows(&state, SHOW_DEMO_QR));
    assert_eq!(displayed_demo_qr(&state), None);
    assert!(state.backend.is_none());
}

#[test]
fn demo_invite_qr_rejects_non_demo_and_malformed_links_without_reusing_old_clicks() {
    let mut state = offline_demo_invite("demo-invite-qr-prefix");
    let original_link = Arc::clone(state.active_invite_link().unwrap());
    let wrong_generation = super::demo_invite_link(&ChatId::from(CHAT_RUST_CORE), 99);
    // Direct test-only corruption of the stored payload. The demo now rejects
    // even well-shaped unsolicited backend invite events at the source.
    for link in [
        "https://chat.whatsapp.com/0000000000000000000000",
        "https://invite.example.invalid/demo/000000000000000000000!",
        "https://invite.example.invalid/demo/short",
        wrong_generation.as_ref(),
    ] {
        let stale = pending_demo_qr_click(&state, true);
        state.groups.invite.as_mut().expect("demo invite").link = Some(Arc::from(link));
        group(&mut state, GroupAction::CancelConfirm);
        group(&mut state, stale.clone());
        assert!(state.demo_invite_qr_view().is_none());
        assert!(!shows(&state, SHOW_DEMO_QR));

        state.groups.invite.as_mut().expect("demo invite").link = Some(Arc::clone(&original_link));
        group(&mut state, GroupAction::CancelConfirm);
        group(&mut state, stale);
        assert_eq!(displayed_demo_qr(&state), None);
        assert!(shows(&state, SHOW_DEMO_QR));
    }
    press(&mut state, SHOW_DEMO_QR);
    assert_eq!(displayed_demo_qr(&state), Some(original_link.as_ref()));
    assert!(state.backend.is_none());
}

#[test]
fn demo_invite_qr_never_exposes_a_previous_revision_after_a_delayed_link_event() {
    let mut state = offline_demo_invite("demo-invite-qr-late-link");
    let old = state
        .active_invite_link()
        .cloned()
        .expect("first demo link");
    let stale_show = pending_demo_qr_click(&state, true);

    group(&mut state, GroupAction::ResetInviteLink);
    group(&mut state, GroupAction::Confirm);
    let current = state
        .active_invite_link()
        .cloned()
        .expect("reset demo link");
    assert_ne!(old, current);
    assert_eq!(state.groups.invite.as_ref().unwrap().demo_resets, 1);
    let current_show = pending_demo_qr_click(&state, true);
    let late_event = |reset| GroupEvent::InviteLink {
        chat_id: ChatId::from(CHAT_RUST_CORE),
        link: Arc::clone(&old),
        reset,
    };

    group_event(&mut state, late_event(false));
    assert!(Arc::ptr_eq(state.active_invite_link().unwrap(), &current));
    group(&mut state, stale_show);
    assert_eq!(displayed_demo_qr(&state), None);
    group(&mut state, current_show);
    assert_eq!(displayed_demo_qr(&state), Some(current.as_ref()));

    // A delayed reset response cannot replace an already-visible current QR.
    group_event(&mut state, late_event(true));
    assert!(Arc::ptr_eq(state.active_invite_link().unwrap(), &current));
    assert_eq!(displayed_demo_qr(&state), Some(current.as_ref()));
    press(&mut state, HIDE_DEMO_QR);
    press(&mut state, SHOW_DEMO_QR);
    assert_eq!(displayed_demo_qr(&state), Some(current.as_ref()));
    assert!(state.backend.is_none());
    assert!(state.demo_store.is_some());
}

#[test]
fn demo_invite_qr_keeps_each_group_revision_after_switching_groups() {
    let mut state = offline_demo_invite("demo-invite-qr-reopen-groups");
    let first_id = ChatId::from(CHAT_RUST_CORE);
    let second_id = ChatId::from(crate::state::demo_seed::CHAT_CYCLING);
    let initial_a = state
        .active_invite_link()
        .cloned()
        .expect("first demo group");
    let stale_a = pending_demo_qr_click(&state, true);
    group(&mut state, GroupAction::ResetInviteLink);
    group(&mut state, GroupAction::Confirm);
    let reset_a = state
        .active_invite_link()
        .cloned()
        .expect("reset first group");
    assert_ne!(initial_a, reset_a);

    // Grant admin only in the second fictional group's local test data.
    state.edit_demo_group(&second_id, |details| {
        details
            .participants
            .iter_mut()
            .find(|member| member.jid.as_ref() == crate::state::demo_seed::DEMO_SELF_JID)
            .expect("second demo member")
            .is_admin = true;
    });
    let _ = state.update(Message::SelectChat(second_id.clone()));
    group(&mut state, GroupAction::OpenInvite);
    assert_eq!(state.right_drawer, RightDrawerMode::GroupInvite);
    let initial_b = state
        .active_invite_link()
        .cloned()
        .expect("second demo group");
    assert_ne!(initial_b, reset_a);
    group(&mut state, GroupAction::ResetInviteLink);
    group(&mut state, GroupAction::Confirm);
    let reset_b = state
        .active_invite_link()
        .cloned()
        .expect("reset second group");
    assert_ne!(initial_b, reset_b);

    let _ = state.update(Message::SelectChat(first_id));
    group(&mut state, GroupAction::OpenInvite);
    assert_eq!(
        state.active_invite_link().unwrap().as_ref(),
        reset_a.as_ref()
    );
    group(&mut state, stale_a);
    assert_eq!(displayed_demo_qr(&state), None);
    press(&mut state, SHOW_DEMO_QR);
    assert_eq!(displayed_demo_qr(&state), Some(reset_a.as_ref()));

    let _ = state.update(Message::SelectChat(second_id));
    group(&mut state, GroupAction::OpenInvite);
    assert_eq!(
        state.active_invite_link().unwrap().as_ref(),
        reset_b.as_ref()
    );
    assert_eq!(displayed_demo_qr(&state), None);
    press(&mut state, SHOW_DEMO_QR);
    assert_eq!(displayed_demo_qr(&state), Some(reset_b.as_ref()));
    assert!(state.backend.is_none());
}

#[test]
fn demo_invite_qr_rejects_backend_even_when_demo_store_and_config_remain() {
    let mut state = offline_demo_invite("demo-invite-qr-mixed");
    let stale = pending_demo_qr_click(&state, true);
    let (backend, commands) = crate::backend::BackendHandle::with_command_receiver(
        &crate::backend::test_support::temp_dir("demo-invite-qr-mixed-receiver"),
    )
    .expect("mock backend");
    state.backend = Some(backend);
    assert!(state.demo_store.is_some());
    assert!(state.is_demo_mode());

    group(&mut state, stale.clone());
    assert!(state.demo_invite_qr_view().is_none());
    assert!(!shows(&state, SHOW_DEMO_QR));
    assert!(commands.is_empty());

    // Retain the mock handle through the assertion: its Drop queues Shutdown.
    let retained_backend = state.backend.take().unwrap();
    group(&mut state, GroupAction::CancelConfirm);
    group(&mut state, stale);
    assert_eq!(displayed_demo_qr(&state), None);
    assert!(shows(&state, SHOW_DEMO_QR));
    press(&mut state, SHOW_DEMO_QR);
    assert!(displayed_demo_qr(&state).is_some());
    assert!(commands.is_empty());
    drop(retained_backend);
}

fn min_qr_demo(label: &str) -> AppState {
    let mut state = offline_demo_invite(label);
    let size = crate::desktop::window_prefs::MIN_SIZE;
    let _ = state.update(Message::WindowResized(size.width, size.height));
    assert!(state.is_narrow_single_pane());
    state
}

#[test]
fn demo_invite_qr_narrow_keeps_the_drawer_and_escape_closes_only_the_top_layer() {
    let mut state = min_qr_demo("demo-invite-qr-narrow-escape");
    let size = crate::desktop::window_prefs::MIN_SIZE;
    let messages: Vec<_> = {
        let mut root = iced_test::Simulator::with_size(
            iced::Settings::default(),
            size,
            crate::views::root(&state),
        );
        root.click(SHOW_DEMO_QR)
            .expect("show is visible at the minimum viewport");
        root.into_messages().collect()
    };
    let [Message::Groups(show @ GroupAction::SetDemoInviteQr { visible: true, .. })] =
        messages.as_slice()
    else {
        panic!("one deliberate Show click should reveal the synthetic QR");
    };
    let _ = state.update(Message::Groups(show.clone()));
    assert!(displayed_demo_qr(&state).is_some());
    {
        let mut root = iced_test::Simulator::with_size(
            iced::Settings::default(),
            size,
            crate::views::root(&state),
        );
        assert!(
            root.find(HIDE_DEMO_QR)
                .expect("hide action")
                .visible_bounds()
                .is_some()
        );
        assert!(
            root.find(INERT_DEMO_QR)
                .expect("inert QR label")
                .visible_bounds()
                .is_some()
        );
        let _ = root
            .snapshot(&state.theme())
            .expect("draw narrow offline drawer");
    }
    let escape = || {
        let [event] = crate::views::test_support::press(
            iced::keyboard::key::Named::Escape,
            iced::keyboard::Modifiers::empty(),
        );
        super::super::shortcuts::from_event(
            event,
            iced::event::Status::Ignored,
            iced::window::Id::unique(),
        )
        .expect("regular Escape shortcut")
    };
    let _ = state.update(escape());
    assert_eq!(state.right_drawer, RightDrawerMode::GroupInvite);
    assert_eq!(displayed_demo_qr(&state), None);
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_RUST_CORE)));
    {
        let mut root = iced_test::Simulator::with_size(
            iced::Settings::default(),
            size,
            crate::views::root(&state),
        );
        assert!(
            root.find("Copy link")
                .expect("original drawer action")
                .visible_bounds()
                .is_some()
        );
        assert!(
            root.find("Reset link")
                .expect("original drawer action")
                .visible_bounds()
                .is_some()
        );
        assert!(
            root.find(SHOW_DEMO_QR)
                .expect("show again")
                .visible_bounds()
                .is_some()
        );
    }
    let _ = state.update(escape());
    assert_eq!(state.right_drawer, RightDrawerMode::Closed);
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_RUST_CORE)));
}

#[test]
fn demo_invite_qr_loses_scope_under_a_popup_or_different_route() {
    use crate::model::{NavTab, Popup};
    let mut state = min_qr_demo("demo-invite-qr-modal-scope");
    let old = pending_demo_qr_click(&state, true);
    let _ = state.update(Message::TogglePopup(Popup::AttachMenu));
    assert!(state.demo_invite_qr_view().is_none());
    let _ = state.update(Message::EscapePressed);
    assert_eq!(state.right_drawer, RightDrawerMode::GroupInvite);
    group(&mut state, old);
    assert_eq!(displayed_demo_qr(&state), None);

    let old = pending_demo_qr_click(&state, true);
    let _ = state.update(Message::SelectNavTab(NavTab::Settings));
    assert!(state.demo_invite_qr_view().is_none());
    let _ = state.update(Message::SelectNavTab(NavTab::Chats));
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
    group(&mut state, GroupAction::OpenInvite);
    assert!(state.demo_invite_qr_view().is_some());
    group(&mut state, old);
    assert_eq!(displayed_demo_qr(&state), None);
    assert!(state.backend.is_none());
}

#[test]
fn demo_invite_qr_reveal_clears_the_background_composer_focus() {
    use futures::{StreamExt, executor::block_on};
    use iced::advanced::widget::Operation;
    use iced::advanced::widget::operation::{Focusable, focusable};
    use iced::widget::Id;
    use iced_test::core::{clipboard, mouse, renderer::Headless};
    use iced_test::runtime::{Action as Effect, UserInterface, task, user_interface};

    struct ComposerFocus(Option<bool>);
    impl Operation for ComposerFocus {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }

        fn focusable(&mut self, id: Option<&Id>, _: iced::Rectangle, state: &mut dyn Focusable) {
            if id == Some(&Id::new(crate::state::COMPOSER_ID)) {
                self.0 = Some(state.is_focused());
            }
        }
    }

    let mut state = min_qr_demo("demo-invite-qr-keyboard-focus");
    state.type_draft("synthetic unsent draft");
    let intent = pending_demo_qr_click(&state, true);
    let mut effects =
        task::into_stream(state.update(Message::Groups(intent))).expect("clear focus task");
    let Some(Effect::Widget(mut operation)) = block_on(effects.next()) else {
        panic!("Show must schedule one focus-clearing widget operation");
    };
    drop(effects);
    let prefs = iced::Settings::default();
    let backend = std::env::var("ICED_TEST_BACKEND").ok();
    let mut renderer = block_on(<iced::Renderer as Headless>::new(
        prefs.default_font,
        prefs.default_text_size,
        backend.as_deref(),
    ))
    .expect("headless renderer");
    let mut root = UserInterface::build(
        crate::views::root(&state),
        crate::desktop::window_prefs::MIN_SIZE,
        user_interface::Cache::default(),
        &mut renderer,
    );
    root.operate(
        &renderer,
        &mut focusable::focus(Id::new(crate::state::COMPOSER_ID)),
    );
    let mut before = ComposerFocus(None);
    root.operate(&renderer, &mut before);
    assert_eq!(before.0, Some(true));
    root.operate(&renderer, operation.as_mut());
    let mut after = ComposerFocus(None);
    root.operate(&renderer, &mut after);
    assert_eq!(after.0, Some(false));

    let events = crate::views::test_support::press(
        iced::keyboard::key::Named::Enter,
        iced::keyboard::Modifiers::empty(),
    );
    let mut messages = Vec::new();
    let _ = root.update(
        &events,
        mouse::Cursor::Unavailable,
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    assert!(
        messages
            .iter()
            .all(|m| !matches!(m, Message::SendComposerMessage))
    );
}
