use super::super::test_support::{demo_state, interact};
use super::view;
use crate::model::{MessageContent, PollOptionView};
use crate::state::compose::ComposeAction;
use crate::state::selection::SelectionAction;
use crate::state::{AppState, Message};

fn with_poll(label: &str) -> AppState {
    let mut state = demo_state(label);
    for action in [
        ComposeAction::OpenPoll,
        ComposeAction::PollQuestionChanged("Lunch?".into()),
        ComposeAction::PollOptionChanged(0, "Soup".into()),
        ComposeAction::PollOptionChanged(1, "Salad".into()),
        ComposeAction::SubmitPoll,
    ] {
        let _ = state.update(Message::Compose(action));
    }
    state
}

fn chosen(state: &AppState) -> Vec<&str> {
    let Some(MessageContent::Poll { options, .. }) = state.messages.last().map(|m| &m.content)
    else {
        return Vec::new();
    };
    options
        .iter()
        .filter(|option: &&PollOptionView| option.selected_by_me)
        .map(|option| option.name.as_str())
        .collect()
}

#[test]
fn clicking_a_poll_option_votes_for_it() {
    let mut state = with_poll("view_vote");
    interact(&mut state, view, |ui| {
        ui.click("Salad").expect("option");
    });
    assert_eq!(chosen(&state), ["Salad"]);
}

#[test]
fn in_selection_mode_a_click_on_a_message_selects_it_and_does_not_vote() {
    let mut state = with_poll("view_select");
    let _ = state.update(Message::Selection(SelectionAction::Start(None)));

    interact(&mut state, view, |ui| {
        ui.click("Salad").expect("row");
    });

    assert_eq!(state.selected_messages().len(), 1);
    assert!(chosen(&state).is_empty());
    interact(&mut state, view, |ui| {
        assert!(ui.find("1 selected").is_ok());
    });
}
