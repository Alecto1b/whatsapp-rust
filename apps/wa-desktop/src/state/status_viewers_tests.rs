use crate::backend::BackendHandle;
use crate::backend::api::{FeatureCommand, FeatureEvent, StatusViewer, StatusViewers, StatusViews};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, ChatId, Popup, ThemeMode};
use crate::state::{AppState, Message};
use crate::views::STATUS_VIEWERS_COUNTER_ID;
use crate::views::test_support::{click_label, demo_state_with, interact, shows_label};
use async_channel::Receiver;
use iced::Point;
use iced::widget::Id;
use iced_test::simulator::click;
use std::sync::Arc;

const ANA: &str = "15550100021@s.whatsapp.net";
const NO_PHOTO_YET: &str = "15550100022@s.whatsapp.net";

/// A live state with its first status made the account's own, and that status' id.
fn live_with_own_status(label: &str) -> (AppState, Arc<str>, Receiver<BackendCommand>) {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    let own = state.self_sender().0;
    let status = state.statuses.first_mut().expect("demo status");
    status.author_jid = own;
    let id = Arc::clone(&status.id);
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(&format!("{label}-backend")))
            .expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    (state, id, commands)
}

fn sent(commands: &Receiver<BackendCommand>) -> Vec<BackendCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn asked_viewers(commands: &[BackendCommand]) -> Vec<Arc<str>> {
    commands
        .iter()
        .filter_map(|command| match command {
            BackendCommand::Feature(feature) => match feature.as_ref() {
                FeatureCommand::LoadStatusViewers { status_id } => Some(Arc::clone(status_id)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn viewer(jid: &str, name: &str) -> StatusViewer {
    StatusViewer {
        jid: Arc::from(jid),
        name: name.to_string(),
        push_name: None,
        viewed_at: wacore::time::now_secs(),
    }
}

fn seen(total: usize, listed: Vec<StatusViewer>) -> StatusViewers {
    StatusViewers::Seen(StatusViews { total, listed })
}

fn arrive(state: &mut AppState, status_id: &Arc<str>, viewers: StatusViewers) {
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
        Box::new(FeatureEvent::StatusViewersLoaded {
            status_id: Arc::clone(status_id),
            viewers,
        }),
    ))));
}

fn open_list(state: &mut AppState) {
    interact(state, crate::views::root, |ui| {
        assert!(
            ui.click(Id::new(STATUS_VIEWERS_COUNTER_ID)).is_ok(),
            "view count"
        );
    });
}

#[test]
fn your_status_counts_its_viewers_and_lists_them_as_they_arrive() {
    let (mut state, id, commands) = live_with_own_status("viewers-live");
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));
    assert_eq!(asked_viewers(&sent(&commands)), [Arc::clone(&id)]);

    arrive(&mut state, &id, seen(1, vec![viewer(ANA, "Ana Test")]));
    open_list(&mut state);
    assert!(shows_label(&state, "Viewed by 1") && shows_label(&state, "Ana Test"));
    let _ = sent(&commands);

    arrive(
        &mut state,
        &id,
        seen(
            3,
            vec![viewer(NO_PHOTO_YET, "Ben Test"), viewer(ANA, "Ana Test")],
        ),
    );

    assert!(shows_label(&state, "Viewed by 2") && shows_label(&state, "Ben Test"));
    assert!(shows_label(&state, "3"));
    let photos: Vec<ChatId> = sent(&commands)
        .into_iter()
        .filter_map(|command| match command {
            BackendCommand::LoadAvatars { people } => Some(people),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(photos.contains(&ChatId::from(NO_PHOTO_YET)), "{photos:?}");
}

#[test]
fn the_status_holds_while_the_list_is_open_and_closing_it_returns_to_the_status() {
    let (mut state, id, _commands) = live_with_own_status("viewers-pause");
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));
    arrive(&mut state, &id, seen(0, Vec::new()));

    open_list(&mut state);
    assert!(shows_label(&state, "No views yet"));
    let _ = state.update(Message::StatusTick);
    assert_eq!(state.status_elapsed_ms, 0);

    let _ = state.update(Message::EscapePressed);
    assert_eq!(state.popup, Popup::None);
    assert!(!shows_label(&state, "No views yet"));
    assert_eq!(state.active_status_id, Some(id));
    let _ = state.update(Message::StatusTick);
    assert!(state.status_elapsed_ms > 0);
}

#[test]
fn with_read_receipts_off_the_list_says_why_there_are_no_views() {
    let (mut state, id, _commands) = live_with_own_status("viewers-off");
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));
    arrive(&mut state, &id, StatusViewers::ReadReceiptsOff);

    assert!(!shows_label(&state, "0"));
    open_list(&mut state);

    assert!(shows_label(&state, "Views not available"));
    assert!(shows_label(
        &state,
        "Can't see views because you disabled Read receipts in Settings > Account > Privacy"
    ));
}

#[test]
fn someone_elses_status_has_no_viewers_and_a_late_answer_is_dropped() {
    let (mut state, id, commands) = live_with_own_status("viewers-other");
    let other = Arc::clone(&state.statuses.get(1).expect("second status").id);
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));
    arrive(&mut state, &id, seen(1, vec![viewer(ANA, "Ana Test")]));
    open_list(&mut state);
    let _ = sent(&commands);

    let _ = state.update(Message::SelectStatus(Arc::clone(&other)));
    arrive(&mut state, &id, seen(1, vec![viewer(ANA, "Ana Test")]));

    assert!(asked_viewers(&sent(&commands)).is_empty());
    assert_eq!(state.status_viewers, None);
    assert_eq!(state.popup, Popup::None);
    assert!(!shows_label(&state, "Viewed by 1"));
}

#[test]
fn a_click_beside_the_list_closes_it_and_one_inside_does_not() {
    let (mut state, id, _commands) = live_with_own_status("viewers-close");
    let _ = state.update(Message::SelectStatus(Arc::clone(&id)));
    arrive(&mut state, &id, seen(1, vec![viewer(ANA, "Ana Test")]));
    open_list(&mut state);

    click_label(&mut state, "Viewed by 1");
    assert_eq!(state.popup, Popup::StatusViewers);

    interact(&mut state, crate::views::root, |ui| {
        ui.point_at(Point::new(20.0, 400.0));
        let _ = ui.simulate(click());
    });
    assert_eq!(state.popup, Popup::None);
    assert!(state.active_status_id.is_some());
}
