use super::super::groups::GroupAction;
use super::super::groups::tests::{group_commands, group_event, live, shows};
use super::RequestState;
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent, JoinRequest, JoinRequestError};
use crate::model::{BackendCommand, ChatId, RightDrawerMode, ThemeMode};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
use crate::state::{AppState, Message};
use crate::views::group_requests::answer_id;
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

const NOAH: &str = "15550100001@s.whatsapp.net";
const IVY: &str = "15550100002@s.whatsapp.net";

fn rust_core() -> ChatId {
    ChatId::from(CHAT_RUST_CORE)
}

fn admin() -> GroupControls {
    GroupControls {
        i_am_admin: true,
        approval: true,
        me: Some(Arc::from("15550100000@s.whatsapp.net")),
        ..GroupControls::default()
    }
}

fn request(member: &str, name: &str, requested_at: i64) -> JoinRequest {
    JoinRequest {
        member: ChatId::from(member),
        name: Arc::from(name),
        push_name: None,
        requested_at: Some(requested_at),
    }
}

fn both() -> Vec<JoinRequest> {
    vec![
        request(IVY, "Ivy Stone", 1_700_000_000),
        request(NOAH, "Noah Vale", 1_700_100_000),
    ]
}

fn controls(state: &mut AppState, controls: GroupControls) {
    group_event(
        state,
        GroupEvent::Controls {
            chat_id: rust_core(),
            controls,
        },
    );
}

fn loaded(state: &mut AppState, requests: Vec<JoinRequest>) {
    group_event(
        state,
        GroupEvent::JoinRequestsLoaded {
            chat_id: rust_core(),
            requests: Ok(requests),
        },
    );
}

fn answered(state: &mut AppState, member: &str, result: Result<(), JoinRequestError>) {
    group_event(
        state,
        GroupEvent::JoinRequestAnswered {
            chat_id: rust_core(),
            member: ChatId::from(member),
            approve: true,
            result,
        },
    );
}

fn group(state: &mut AppState, action: GroupAction) {
    let _ = state.update(Message::Groups(action));
}

/// Presses in a window tall enough to hold the whole info drawer.
fn press_tall(state: &mut AppState, click: impl FnOnce(&mut iced_test::Simulator<'_, Message>)) {
    let messages: Vec<_> = {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            (1200.0, 1600.0),
            crate::views::root(state),
        );
        click(&mut ui);
        ui.into_messages().collect()
    };
    for message in messages {
        let _ = state.update(message);
    }
}

fn press(state: &mut AppState, label: &str) {
    press_tall(state, |ui| {
        ui.click(label).expect(label);
    });
}

fn click_answer(state: &mut AppState, member: &str, approve: bool) {
    let id = answer_id(&ChatId::from(member), approve);
    press_tall(state, |ui| {
        ui.click(id).expect("answer button");
    });
}

fn state_of(state: &AppState, member: &str) -> Option<RequestState> {
    state
        .join_requests(&rust_core())
        .iter()
        .find(|row| row.request.member.as_str() == member)
        .map(|row| row.state)
}

/// A live admin of a group with approval on, looking at its info.
fn reviewing(label: &str) -> (AppState, async_channel::Receiver<BackendCommand>) {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(rust_core()));
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    let commands = live(&mut state, &format!("{label}-backend"));
    controls(&mut state, admin());
    loaded(&mut state, both());
    (state, commands)
}

#[test]
fn admins_open_pending_requests_and_answer_them() {
    let (mut state, commands) = reviewing("join-requests-answer");
    press(&mut state, "Pending requests");
    assert_eq!(state.right_drawer, RightDrawerMode::GroupRequests);
    assert!(shows(&state, "Noah Vale"));
    assert!(
        group_commands(&commands).contains(&GroupCommand::LoadJoinRequests {
            chat_id: rust_core()
        })
    );

    click_answer(&mut state, NOAH, true);
    click_answer(&mut state, IVY, false);
    group(
        &mut state,
        GroupAction::AnswerRequest(ChatId::from(NOAH), false),
    );
    assert_eq!(
        group_commands(&commands),
        [
            GroupCommand::AnswerJoinRequest {
                chat_id: rust_core(),
                member: ChatId::from(NOAH),
                approve: true,
            },
            GroupCommand::AnswerJoinRequest {
                chat_id: rust_core(),
                member: ChatId::from(IVY),
                approve: false,
            },
        ]
    );

    answered(&mut state, NOAH, Ok(()));
    group_event(
        &mut state,
        GroupEvent::JoinRequestAnswered {
            chat_id: rust_core(),
            member: ChatId::from(IVY),
            approve: false,
            result: Ok(()),
        },
    );
    loaded(&mut state, Vec::new());
    assert!(shows(&state, "Approved"));
    assert!(shows(&state, "Rejected"));

    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    assert!(!shows(&state, "Pending requests"));
}

#[test]
fn a_request_that_failed_is_no_longer_counted() {
    let (mut state, _commands) = reviewing("join-requests-failed");
    group(&mut state, GroupAction::OpenRequests);
    group(
        &mut state,
        GroupAction::AnswerRequest(ChatId::from(NOAH), true),
    );
    answered(&mut state, NOAH, Err(JoinRequestError::Person(404)));

    let details = state.active_group_details().expect("details");
    assert_eq!(state.pending_request_count(details), 1);
}

#[test]
fn members_and_groups_without_approval_see_no_pending_requests() {
    let (mut state, commands) = reviewing("join-requests-hidden");
    assert!(shows(&state, "Pending requests"));

    controls(
        &mut state,
        GroupControls {
            approval: false,
            ..admin()
        },
    );
    assert!(!shows(&state, "Pending requests"));

    controls(
        &mut state,
        GroupControls {
            i_am_admin: false,
            ..admin()
        },
    );
    assert!(!shows(&state, "Pending requests"));
    group(&mut state, GroupAction::OpenRequests);
    assert_ne!(state.right_drawer, RightDrawerMode::GroupRequests);
    group(
        &mut state,
        GroupAction::AnswerRequest(ChatId::from(NOAH), true),
    );
    assert!(group_commands(&commands).is_empty());
}

#[test]
fn a_list_arriving_after_admin_rights_are_lost_does_not_restore_rows_or_request_photos() {
    let (mut state, commands) = reviewing("join-requests-late-list");
    controls(
        &mut state,
        GroupControls {
            i_am_admin: false,
            ..admin()
        },
    );
    while commands.try_recv().is_ok() {}
    loaded(&mut state, both());

    assert!(state.join_requests(&rust_core()).is_empty());
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok())
            .any(|command| matches!(command, BackendCommand::LoadAvatars { .. }))
    );
}

#[test]
fn switching_approval_off_closes_review_and_ignores_late_list_and_actions() {
    let (mut state, commands) = reviewing("join-requests-approval-off");
    group(&mut state, GroupAction::OpenRequests);
    assert_eq!(state.right_drawer, RightDrawerMode::GroupRequests);
    controls(
        &mut state,
        GroupControls {
            approval: false,
            ..admin()
        },
    );
    while commands.try_recv().is_ok() {}
    loaded(&mut state, both());
    group(&mut state, GroupAction::OpenRequests);
    group(
        &mut state,
        GroupAction::AnswerRequest(ChatId::from(NOAH), true),
    );
    assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
    assert!(state.join_requests(&rust_core()).is_empty());
    assert!(group_commands(&commands).is_empty());
}

#[test]
fn losing_admin_rights_closes_the_drawer_and_ignores_the_late_answer() {
    let (mut state, _commands) = reviewing("join-requests-demoted");
    press(&mut state, "Pending requests");
    click_answer(&mut state, NOAH, true);

    controls(
        &mut state,
        GroupControls {
            i_am_admin: false,
            ..admin()
        },
    );
    assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
    state.toast_error = None;
    answered(&mut state, NOAH, Err(JoinRequestError::Group(401)));
    assert_eq!(state.toast_error, None);
    assert!(state.join_requests(&rust_core()).is_empty());
}

#[test]
fn refusals_say_why_and_leave_the_row_usable_when_it_can_be_retried() {
    let (mut state, _commands) = reviewing("join-requests-refused");
    press(&mut state, "Pending requests");
    let cases = [
        (
            JoinRequestError::Person(409),
            RequestState::Approved,
            "Noah Vale has already been added to the group.",
        ),
        (
            JoinRequestError::Person(404),
            RequestState::Failed,
            "Request no longer exists.",
        ),
        (
            JoinRequestError::Group(429),
            RequestState::Pending,
            "Please try again later.",
        ),
        (
            JoinRequestError::Unknown,
            RequestState::Pending,
            "Something went wrong. Please try again later.",
        ),
    ];
    for (error, after, notice) in cases {
        loaded(&mut state, Vec::new());
        let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
        loaded(&mut state, both());
        group(&mut state, GroupAction::OpenRequests);
        click_answer(&mut state, NOAH, true);

        answered(&mut state, NOAH, Err(error));

        assert_eq!(state_of(&state, NOAH), Some(after), "{error:?}");
        assert_eq!(state.toast_error.as_deref(), Some(notice), "{error:?}");
        assert_eq!(state.right_drawer, RightDrawerMode::GroupRequests);
    }

    loaded(&mut state, both());
    click_answer(&mut state, IVY, true);
    answered(&mut state, IVY, Err(JoinRequestError::Group(401)));
    assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
}

#[test]
fn switching_groups_leaves_the_drawer_and_keeps_the_answer_off_screen() {
    let (mut state, _commands) = reviewing("join-requests-switched");
    press(&mut state, "Pending requests");
    click_answer(&mut state, NOAH, true);

    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    assert_ne!(state.right_drawer, RightDrawerMode::GroupRequests);
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
    answered(&mut state, NOAH, Err(JoinRequestError::Group(404)));

    assert_eq!(state.right_drawer, RightDrawerMode::SearchInChat);
    assert_eq!(state_of(&state, NOAH), Some(RequestState::Failed));
}
