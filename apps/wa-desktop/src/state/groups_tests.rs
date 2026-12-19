use crate::backend::BackendHandle;
use crate::backend::api::{FeatureCommand, FeatureEvent, GroupCommand, GroupEvent};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, ChatId, NavTab, ThemeMode};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN, DEMO_SELF_JID};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

pub(crate) fn press(state: &mut AppState, label: &str) {
    let messages: Vec<_> = {
        let mut ui = iced_test::simulator(crate::views::root(state));
        ui.click(label).expect(label);
        ui.into_messages().collect()
    };
    for message in messages {
        let _ = state.update(message);
    }
}

pub(crate) fn shows(state: &AppState, label: &str) -> bool {
    iced_test::simulator(crate::views::root(state))
        .find(label)
        .is_ok()
}

pub(crate) fn group_commands(
    commands: &async_channel::Receiver<BackendCommand>,
) -> Vec<GroupCommand> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match *feature {
                FeatureCommand::Group(group) => Some(group),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub(crate) fn live(state: &mut AppState, label: &str) -> async_channel::Receiver<BackendCommand> {
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    commands
}

pub(crate) fn group_event(state: &mut AppState, event: GroupEvent) {
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
        Box::new(FeatureEvent::Group(event)),
    ))));
}

fn new_group_with_maya_and_owen(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
    press(&mut state, "New group");
    assert!(shows(&state, "Add group members"));
    press(&mut state, "Maya Lin");
    press(&mut state, "Owen Brooks");
    state
}

#[test]
fn new_group_needs_a_member_before_next_and_a_subject_before_create() {
    let mut state = demo_state_with("new-group-gates", ThemeMode::Dark, false);
    let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
    press(&mut state, "New group");
    let _ = state.update(Message::Groups(super::GroupAction::Next));
    assert!(shows(&state, "Add group members"));

    press(&mut state, "Maya Lin");
    let _ = state.update(Message::Groups(super::GroupAction::Next));
    assert!(shows(&state, "New group"));
    let chats_before = state.chats.len();
    let _ = state.update(Message::Groups(super::GroupAction::SubjectChanged(
        "   ".to_string(),
    )));
    let _ = state.update(Message::Groups(super::GroupAction::Create));
    assert_eq!(state.chats.len(), chats_before);
    assert!(state.groups.new_group.is_some());
}

#[test]
fn unpicking_a_chip_drops_the_member_and_back_keeps_the_picks() {
    let mut state = new_group_with_maya_and_owen("new-group-chips");
    let _ = state.update(Message::Groups(super::GroupAction::TogglePick(
        ChatId::from(CHAT_MAYA),
        Arc::from("Maya Lin"),
    )));
    let picked = |state: &AppState| -> Vec<String> {
        state
            .groups
            .new_group
            .iter()
            .flat_map(|draft| draft.picker.picked.iter())
            .map(|member| member.name.to_string())
            .collect()
    };
    assert_eq!(picked(&state), ["Owen Brooks"]);

    let _ = state.update(Message::Groups(super::GroupAction::Next));
    let _ = state.update(Message::Groups(super::GroupAction::Back));
    assert!(shows(&state, "Add group members"));
    assert_eq!(picked(&state), ["Owen Brooks"]);
}

#[test]
fn demo_new_group_is_created_with_me_as_admin_and_opened() {
    let mut state = new_group_with_maya_and_owen("new-group-demo");
    let _ = state.update(Message::Groups(super::GroupAction::Next));
    let _ = state.update(Message::Groups(super::GroupAction::SubjectChanged(
        "Trail Crew".to_string(),
    )));
    let _ = state.update(Message::Groups(super::GroupAction::Create));

    let active = state.active_chat().expect("new group open");
    assert!(active.is_group);
    assert_eq!(active.title.as_ref(), "Trail Crew");
    assert_eq!(state.nav_tab, NavTab::Chats);
    assert!(state.groups.new_group.is_none());
    let details = state.active_details.as_ref().expect("details");
    let members: Vec<(&str, bool)> = details
        .participants
        .iter()
        .map(|member| (member.jid.as_ref(), member.is_admin))
        .collect();
    assert_eq!(
        members,
        [
            (DEMO_SELF_JID, true),
            (CHAT_MAYA, false),
            (CHAT_OWEN, false)
        ]
    );
    assert!(shows(&state, "You created group \"Trail Crew\""));
}

#[test]
fn live_new_group_sends_create_and_opens_the_group_it_reports() {
    let mut state = new_group_with_maya_and_owen("new-group-live");
    let commands = live(&mut state, "new-group-live-backend");
    let _ = state.update(Message::Groups(super::GroupAction::Next));
    let _ = state.update(Message::Groups(super::GroupAction::SubjectChanged(
        " Trail Crew ".to_string(),
    )));
    let _ = state.update(Message::Groups(super::GroupAction::Create));
    let _ = state.update(Message::Groups(super::GroupAction::Create));

    assert_eq!(
        group_commands(&commands),
        [GroupCommand::Create {
            subject: "Trail Crew".to_string(),
            members: vec![ChatId::from(CHAT_MAYA), ChatId::from(CHAT_OWEN)],
        }]
    );

    let group = ChatId::from("120363000000000999@g.us");
    group_event(
        &mut state,
        GroupEvent::Created {
            chat_id: group.clone(),
            subject: Arc::from("Trail Crew"),
        },
    );
    assert_eq!(state.active_chat_id, Some(group));
    assert_eq!(
        state.active_chat().map(|chat| chat.title.as_ref()),
        Some("Trail Crew")
    );
    assert!(state.groups.new_group.is_none());
}

#[test]
fn failed_create_lets_the_user_try_again() {
    let mut state = new_group_with_maya_and_owen("new-group-failed");
    let commands = live(&mut state, "new-group-failed-backend");
    let _ = state.update(Message::Groups(super::GroupAction::Next));
    let _ = state.update(Message::Groups(super::GroupAction::SubjectChanged(
        "Trail Crew".to_string(),
    )));
    let _ = state.update(Message::Groups(super::GroupAction::Create));
    group_event(
        &mut state,
        GroupEvent::CreateFailed("Couldn't create group".to_string()),
    );
    assert_eq!(state.toast_error.as_deref(), Some("Couldn't create group"));

    let _ = state.update(Message::Groups(super::GroupAction::Create));
    assert_eq!(group_commands(&commands).len(), 2);
}

#[test]
fn overlong_new_group_subject_stays_editable_until_corrected() {
    for corrected_len in [99, 100] {
        assert_new_group_subject_limit(corrected_len);
    }
}

fn assert_new_group_subject_limit(corrected_len: usize) {
    use super::GroupAction;

    let label = format!("new-group-subject-limit-{corrected_len}");
    let mut state = demo_state_with(&label, ThemeMode::Dark, false);
    let commands = live(&mut state, &format!("{label}-backend"));
    let member = ChatId::from(CHAT_MAYA);
    let corrected = "x".repeat(corrected_len);
    let padded = format!("  {corrected}  ");
    let overlong = format!("  {}  ", "x".repeat(101));
    for action in [
        GroupAction::StartNewGroup,
        GroupAction::TogglePick(member.clone(), Arc::from("Maya Lin")),
        GroupAction::Next,
        GroupAction::SubjectChanged(overlong.clone()),
        GroupAction::Create,
    ] {
        let _ = state.update(Message::Groups(action));
    }

    assert!(group_commands(&commands).is_empty());
    let draft = state
        .groups
        .new_group
        .as_ref()
        .expect("the draft should remain");
    assert_eq!(draft.step, super::NewGroupStep::Subject);
    assert_eq!(draft.subject, overlong);
    assert!(!draft.creating);

    for action in [
        GroupAction::SubjectChanged(padded),
        GroupAction::Create,
        GroupAction::Create,
    ] {
        let _ = state.update(Message::Groups(action));
    }

    assert_eq!(
        group_commands(&commands),
        [GroupCommand::Create {
            subject: corrected,
            members: vec![member],
        }]
    );
}
