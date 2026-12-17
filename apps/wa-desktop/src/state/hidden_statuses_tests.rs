use super::StatusHideAction;
use crate::backend::BackendHandle;
use crate::backend::api::{FeatureCommand, FeatureEvent};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, ChatId, Confirmation, ThemeMode};
use crate::state::open_chat::unlisted_chat;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use async_channel::Receiver;
use std::sync::Arc;

const NUMBER: &str = "15550100777@s.whatsapp.net";
const HIDDEN: &str = "100000000000777@lid";

fn feature(state: &mut AppState, event: FeatureEvent) {
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
        Box::new(event),
    ))));
}

/// A live state whose first status is by `author`, with commands caught in the receiver.
fn live_with_status_by(label: &str, author: &str) -> (AppState, Receiver<BackendCommand>) {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let status = state.statuses.first_mut().expect("demo status");
    status.author_jid = Arc::from(author);
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(&format!("{label}-backend")))
            .expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    (state, commands)
}

fn sent_hides(commands: &Receiver<BackendCommand>) -> Vec<(Arc<str>, bool)> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match *feature {
                FeatureCommand::SetStatusHidden { author, hidden } => Some((author, hidden)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn hidden_authors(state: &AppState) -> Vec<Arc<str>> {
    let [_, _, hidden] = state.status_sections();
    hidden
        .into_iter()
        .map(|status| Arc::clone(&status.author_jid))
        .collect()
}

#[test]
fn hiding_asks_first_then_folds_the_author_away_and_syncs_the_setting() {
    let (mut state, commands) = live_with_status_by("hide-ask", NUMBER);

    let _ = state.update(Message::StatusHide(StatusHideAction::Ask(Arc::from(
        NUMBER,
    ))));
    assert_eq!(
        state.confirm,
        Some(Confirmation::HideStatus(Arc::from(NUMBER)))
    );
    assert!(sent_hides(&commands).is_empty());
    assert!(hidden_authors(&state).is_empty());

    let _ = state.update(Message::Confirm);

    assert_eq!(hidden_authors(&state), [Arc::<str>::from(NUMBER)]);
    let [recent, viewed, _] = state.status_sections();
    assert!(
        recent
            .iter()
            .chain(&viewed)
            .all(|status| &*status.author_jid != NUMBER)
    );
    assert_eq!(sent_hides(&commands), [(Arc::from(NUMBER), true)]);
}

#[test]
fn a_hide_refused_by_the_server_brings_the_status_back() {
    let (mut state, _commands) = live_with_status_by("hide-refused", NUMBER);
    let _ = state.update(Message::StatusHide(StatusHideAction::Hide(Arc::from(
        NUMBER,
    ))));

    feature(
        &mut state,
        FeatureEvent::StatusHiddenChanged {
            author: Arc::from(NUMBER),
            hidden: false,
        },
    );

    assert!(hidden_authors(&state).is_empty());
}

#[test]
fn a_hide_synced_under_the_other_address_hides_the_status_and_unhiding_clears_that_address() {
    let (mut state, commands) = live_with_status_by("hide-synced", NUMBER);
    state
        .chats
        .push(unlisted_chat(ChatId::from(NUMBER), Arc::from("Robin Hale")));
    feature(
        &mut state,
        FeatureEvent::PersonChatsLoaded(vec![(Arc::from(HIDDEN), ChatId::from(NUMBER))]),
    );
    feature(
        &mut state,
        FeatureEvent::HiddenStatusesLoaded(vec![Arc::from(HIDDEN)]),
    );
    let status = state.statuses.first_mut().expect("demo status");
    status.author_jid = Arc::from(HIDDEN);

    assert_eq!(hidden_authors(&state), [Arc::<str>::from(HIDDEN)]);

    let status = state.statuses.first_mut().expect("demo status");
    status.author_jid = Arc::from(NUMBER);
    assert!(state.is_status_hidden(NUMBER));

    let _ = state.update(Message::StatusHide(StatusHideAction::Unhide(Arc::from(
        NUMBER,
    ))));

    // Sending the command is not proof that every alias accepted the change.
    assert!(state.is_status_hidden(NUMBER));
    assert_eq!(sent_hides(&commands), [(Arc::from(HIDDEN), false)]);
    feature(
        &mut state,
        FeatureEvent::StatusHiddenChanged {
            author: Arc::from(HIDDEN),
            hidden: false,
        },
    );
    assert!(!state.is_status_hidden(NUMBER));
}

#[test]
fn your_own_status_cannot_be_hidden() {
    let own = demo_state_with("hide-own-jid", ThemeMode::Dark, false)
        .self_sender()
        .0;
    let (mut state, commands) = live_with_status_by("hide-own", &own);

    let _ = state.update(Message::StatusHide(StatusHideAction::Ask(Arc::clone(&own))));
    let _ = state.update(Message::StatusHide(StatusHideAction::Hide(own)));

    assert!(state.confirm.is_none());
    assert!(hidden_authors(&state).is_empty());
    assert!(sent_hides(&commands).is_empty());
    assert!(!state.can_hide_status(state.statuses.first().expect("demo status")));
}

#[test]
fn logging_out_forgets_hidden_authors() {
    let (mut state, _commands) = live_with_status_by("hide-logout", NUMBER);
    feature(
        &mut state,
        FeatureEvent::HiddenStatusesLoaded(vec![Arc::from(NUMBER)]),
    );
    let _ = state.update(Message::StatusHide(StatusHideAction::ToggleSection));

    state.forget_account();

    assert!(!state.is_status_hidden(NUMBER));
    assert!(!state.hidden_statuses.section_open);
}
