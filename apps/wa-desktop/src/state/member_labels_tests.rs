use super::super::groups::GroupAction;
use super::super::groups::tests::{group_commands, group_event, live};
use crate::backend::api::{GroupCommand, GroupControls, GroupEvent};
use crate::model::{BackendCommand, ChatId, RightDrawerMode, ThemeMode};
use crate::state::demo_seed::{CHAT_RUST_CORE, DEMO_SELF_JID};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

const MAYA: &str = "15550100101@s.whatsapp.net";

fn rust_core() -> ChatId {
    ChatId::from(CHAT_RUST_CORE)
}

fn rust_core_info(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let _ = state.update(Message::SelectChat(rust_core()));
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    state
}

fn live_participant(label: &str) -> (AppState, async_channel::Receiver<BackendCommand>) {
    let mut state = rust_core_info(label);
    let commands = live(&mut state, &format!("{label}-backend"));
    group_event(
        &mut state,
        GroupEvent::Controls {
            chat_id: rust_core(),
            controls: GroupControls {
                me: Some(Arc::from(DEMO_SELF_JID)),
                ..GroupControls::default()
            },
        },
    );
    (state, commands)
}

fn labels(state: &mut AppState, labels: &[(&str, &str)]) {
    group_event(
        state,
        GroupEvent::MemberLabels {
            chat_id: rust_core(),
            labels: labels
                .iter()
                .map(|(member, label)| (Arc::from(*member), Arc::from(*label)))
                .collect(),
        },
    );
}

fn group(state: &mut AppState, action: GroupAction) {
    let _ = state.update(Message::Groups(action));
}

fn draft(state: &mut AppState, text: &str) {
    group(state, GroupAction::MemberLabelDraft(text.to_string()));
}

/// A window tall enough to hold the whole info drawer.
fn tall(state: &AppState) -> iced_test::Simulator<'_, Message> {
    iced_test::Simulator::with_size(
        iced::Settings::default(),
        (1200.0, 1600.0),
        crate::views::root(state),
    )
}

fn shows(state: &AppState, label: &str) -> bool {
    tall(state).find(label).is_ok()
}

fn press(state: &mut AppState, label: &str) {
    let messages: Vec<_> = {
        let mut ui = tall(state);
        ui.click(label).expect(label);
        ui.into_messages().collect()
    };
    for message in messages {
        let _ = state.update(message);
    }
}

fn sent(label: &str) -> GroupCommand {
    GroupCommand::SetMemberLabel {
        chat_id: rust_core(),
        member: ChatId::from(DEMO_SELF_JID),
        label: label.to_string(),
    }
}

#[test]
fn members_tags_show_in_the_list() {
    let (mut state, _commands) = live_participant("member-tags-list");
    assert!(!shows(&state, "Treasurer"));

    labels(&mut state, &[(MAYA, "Treasurer")]);

    assert!(shows(&state, "Treasurer"));
}

#[test]
fn only_a_valid_changed_tag_is_saved() {
    let (mut state, commands) = live_participant("member-tags-add");
    press(&mut state, "Add member tag");

    for refused in ["", "a", "   ", "run/stop", "x@y"] {
        draft(&mut state, refused);
        group(&mut state, GroupAction::SaveMemberLabel);
    }
    assert!(group_commands(&commands).is_empty());
    assert!(shows(&state, "Tag includes an unsupported character."));

    draft(&mut state, "  Release lead  ");
    press(&mut state, "Save");
    assert_eq!(group_commands(&commands), [sent("Release lead")]);
    assert!(state.groups.label_draft.is_none());
}

#[test]
fn your_tag_is_deleted_after_a_confirmation_and_a_failure_is_said() {
    let (mut state, commands) = live_participant("member-tags-delete");
    labels(&mut state, &[(DEMO_SELF_JID, "Release lead")]);
    press(&mut state, "Release lead");
    press(&mut state, "Edit member tag");

    press(&mut state, "Delete");
    assert!(shows(&state, "Delete member tag?"));
    assert!(group_commands(&commands).is_empty());
    group(&mut state, GroupAction::Confirm);
    assert_eq!(group_commands(&commands), [sent("")]);

    group_event(
        &mut state,
        GroupEvent::MemberLabelAnswered {
            deleted: true,
            applied: false,
        },
    );
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't delete member tag. Please try again.")
    );
}

#[test]
fn invisible_characters_in_a_tag_are_not_shown() {
    let (mut state, _commands) = live_participant("member-tags-invisible");

    labels(
        &mut state,
        &[
            (MAYA, "\u{202e}Trea\u{200b}su\u{2028}rer\u{2069}"),
            (DEMO_SELF_JID, "\u{200f}\u{2029}\u{feff} "),
        ],
    );

    assert!(shows(&state, "Treasurer"));
    assert!(shows(&state, "Add member tag"));
}

#[test]
fn the_input_stops_where_a_tag_gets_too_long_to_save() {
    let (mut state, _commands) = live_participant("member-tags-long");
    press(&mut state, "Add member tag");

    draft(&mut state, &"\u{1f600}".repeat(20));

    let typed = state.groups.label_draft.clone().expect("draft");
    assert_eq!(typed.text, "\u{1f600}".repeat(15));
    assert!(state.member_label_savable(&typed));
}

#[test]
fn demo_groups_keep_your_tag_locally() {
    let mut state = rust_core_info("member-tags-demo");
    press(&mut state, "Add member tag");
    draft(&mut state, "Release lead");
    group(&mut state, GroupAction::SaveMemberLabel);

    assert!(shows(&state, "Release lead"));
    assert!(!shows(&state, "Add member tag"));
}
