use super::OwnStatusAction;
use crate::backend::BackendHandle;
use crate::backend::api::FeatureCommand;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, Confirmation, Popup, ThemeMode};
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use async_channel::Receiver;
use std::sync::Arc;

/// The demo state with its first status made the account's own, and its id.
fn with_own_status(label: &str) -> (AppState, Arc<str>) {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let own = state.self_sender().0;
    let status = state.statuses.first_mut().expect("demo status");
    status.author_jid = own;
    let id = Arc::clone(&status.id);
    (state, id)
}

fn go_live(state: &mut AppState, label: &str) -> Receiver<BackendCommand> {
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(&format!("{label}-backend")))
            .expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    commands
}

fn sent_deletes(commands: &Receiver<BackendCommand>) -> Vec<Arc<str>> {
    std::iter::from_fn(|| commands.try_recv().ok())
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match *feature {
                FeatureCommand::DeleteStatus { status_id } => Some(status_id),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn has_status(state: &AppState, id: &str) -> bool {
    state.statuses.iter().any(|status| &*status.id == id)
}

#[test]
fn deleting_your_status_asks_first_and_it_stays_until_the_backend_removes_it() {
    let (mut state, id) = with_own_status("own-status-delete");
    let commands = go_live(&mut state, "own-status-delete");
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));

    let _ = state.update(Message::OwnStatus(OwnStatusAction::AskDelete(Arc::clone(
        &id,
    ))));
    assert_eq!(
        state.confirm,
        Some(Confirmation::DeleteStatus(Arc::clone(&id)))
    );
    assert!(sent_deletes(&commands).is_empty());

    let _ = state.update(Message::Confirm);
    assert_eq!(sent_deletes(&commands), [Arc::clone(&id)]);
    assert!(has_status(&state, &id));

    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusRemoved(Arc::clone(&id)),
    )));
    assert!(!has_status(&state, &id));
    assert!(state.active_status_id.is_none());
}

#[test]
fn the_player_stays_on_a_status_while_its_menu_or_delete_confirmation_is_open() {
    let (mut state, id) = with_own_status("own-status-hold");
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));
    let wait = |state: &mut AppState| {
        (0..1_000).for_each(|_| {
            let _ = state.update(Message::StatusTick);
        });
    };

    let _ = state.update(Message::TogglePopup(Popup::StatusMenu));
    wait(&mut state);
    assert_eq!(state.active_status_id.as_ref(), Some(&id));

    let _ = state.update(Message::OwnStatus(OwnStatusAction::AskDelete(Arc::clone(
        &id,
    ))));
    wait(&mut state);
    assert_eq!(state.active_status_id.as_ref(), Some(&id));

    let _ = state.update(Message::CancelConfirm);
    wait(&mut state);
    assert_ne!(state.active_status_id.as_ref(), Some(&id));
}

#[test]
fn someone_elses_status_cannot_be_deleted() {
    let mut state = demo_state_with("other-status-delete", ThemeMode::Dark, false);
    let commands = go_live(&mut state, "other-status-delete");
    let status = state.statuses.first().expect("demo status");
    assert!(!state.can_delete_status(status));
    let id = Arc::clone(&status.id);

    let _ = state.update(Message::OwnStatus(OwnStatusAction::AskDelete(Arc::clone(
        &id,
    ))));
    let _ = state.update(Message::OwnStatus(OwnStatusAction::Delete(Arc::clone(&id))));

    assert!(state.confirm.is_none());
    assert!(sent_deletes(&commands).is_empty());
    assert!(has_status(&state, &id));
}

#[test]
fn a_demo_status_is_deleted_at_once() {
    let (mut state, id) = with_own_status("own-status-demo");

    let _ = state.update(Message::OwnStatus(OwnStatusAction::Delete(Arc::clone(&id))));

    assert!(!has_status(&state, &id));
}
