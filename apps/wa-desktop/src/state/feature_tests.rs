use super::account::AccountAction;
use super::attach_preview::{PreviewAction, read_items};
use super::chats::ChatsAction;
use super::compose::{ComposeAction, DemoContactStage};
use super::demo_seed::{CHAT_MAYA, CHAT_OWEN, CHAT_RUST_CORE};
use super::edit_draft::EditAction;
use super::recording::{CameraState, CaptureAction, VoiceState};
use super::selection::{ForwardAction, SelectionAction};
use super::shortcuts::Shortcut;
use super::updates::UpdatesAction;
use super::{AppState, Message, OLDER_HISTORY_PAGE_SIZE, OLDER_HISTORY_TIMEOUT};
use crate::backend::BackendHandle;
use crate::backend::api::{MAX_FORWARD_TARGETS, VoiceClip};
use crate::backend::capture::fake::FakeLauncher;
use crate::backend::test_support::temp_dir;
use crate::model::{
    AppConfig, AttachKind, ChatId, ChatSummary, DemoMode, MediaKind, MessageContent,
    MessagePageCursor, PeerIdentity, ReceiptStatus, RightDrawerMode, SendAs, ThemeMode, UiMessage,
};
use crate::model::{AuthState, BackendCommand, BackendEvent, StatusItem};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wacore::time::Instant;

fn demo_state(label: &str) -> AppState {
    let dir = temp_dir(label);
    let (mut state, _) = AppState::boot(AppConfig {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
        demo_mode: DemoMode::DemoChats,
        initial_theme: ThemeMode::Dark,
        phone_pair: None,
    });
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
    state
}

fn send_text(state: &mut AppState, text: &str) -> Arc<str> {
    state.type_draft(text);
    let _ = state.update(Message::SendComposerMessage);
    last_id(state)
}

fn last_id(state: &AppState) -> Arc<str> {
    Arc::clone(&state.messages.last().expect("message").id)
}

fn last_content(state: &AppState) -> &MessageContent {
    &state.messages.last().expect("message").content
}

fn open(state: &mut AppState, chat: &str) {
    let _ = state.update(Message::SelectChat(ChatId::from(chat)));
}

#[test]
fn forwarding_copies_every_selected_message_into_every_target() {
    let mut state = demo_state("forward");
    let first = send_text(&mut state, "alpha");
    let second = send_text(&mut state, "beta");

    let _ = state.update(Message::Selection(SelectionAction::Start(Some(second))));
    let _ = state.update(Message::Selection(SelectionAction::Toggle(first)));
    let _ = state.update(Message::Selection(SelectionAction::Forward));
    for chat in [CHAT_OWEN, CHAT_RUST_CORE] {
        let _ = state.update(Message::Forward(ForwardAction::ToggleTarget(ChatId::from(
            chat,
        ))));
    }
    let _ = state.update(Message::Forward(ForwardAction::Send));

    assert!(state.forward.is_none() && state.selection.is_none());
    for chat in [CHAT_OWEN, CHAT_RUST_CORE] {
        open(&mut state, chat);
        let tail: Vec<_> = state.messages.iter().rev().take(2).rev().collect();
        assert!(tail.iter().all(|m| m.is_forwarded && m.from_me));
        assert_eq!(tail[0].content, MessageContent::Text("alpha".into()));
        assert_eq!(tail[1].content, MessageContent::Text("beta".into()));
    }
}

#[test]
fn forward_targets_are_capped() {
    let mut state = demo_state("forward_cap");
    let id = send_text(&mut state, "alpha");
    let _ = state.update(Message::Forward(ForwardAction::Open(vec![id])));
    let chats: Vec<ChatId> = state.chats.iter().map(|c| c.id.clone()).collect();
    for chat in chats {
        let _ = state.update(Message::Forward(ForwardAction::ToggleTarget(chat)));
    }
    let draft = state.forward.as_ref().expect("draft");
    assert_eq!(draft.targets.len(), MAX_FORWARD_TARGETS);
    assert!(state.toast_error.is_some());
}

#[test]
fn bulk_star_and_delete_act_on_the_whole_selection() {
    let mut state = demo_state("selection");
    let first = send_text(&mut state, "alpha");
    let second = send_text(&mut state, "beta");
    let select = |state: &mut AppState| {
        let _ = state.update(Message::Selection(SelectionAction::Start(Some(
            Arc::clone(&first),
        ))));
        let _ = state.update(Message::Selection(SelectionAction::Toggle(Arc::clone(
            &second,
        ))));
    };
    let starred = |state: &AppState| state.messages.iter().filter(|m| m.is_starred).count();
    let before = starred(&state);

    select(&mut state);
    let _ = state.update(Message::Selection(SelectionAction::Star));
    assert_eq!(starred(&state), before + 2);
    select(&mut state);
    let _ = state.update(Message::Selection(SelectionAction::Star));
    assert_eq!(starred(&state), before);

    select(&mut state);
    let _ = state.update(Message::Selection(SelectionAction::RequestDelete));
    let _ = state.update(Message::Shortcut(Shortcut::Escape));
    assert!(state.selection.as_ref().is_some_and(|s| !s.confirm_delete));
    let _ = state.update(Message::Selection(SelectionAction::Delete));
    assert!(
        state
            .messages
            .iter()
            .all(|m| m.id != first && m.id != second)
    );
    assert!(state.selection.is_none());
}

#[test]
fn escape_leaves_selection_before_closing_the_drawer_and_the_chat() {
    let mut state = demo_state("escape");
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    let _ = state.update(Message::Selection(SelectionAction::Start(None)));
    let escape = |state: &mut AppState| {
        let _ = state.update(Message::Shortcut(Shortcut::Escape));
    };

    escape(&mut state);
    assert!(state.selection.is_none());
    assert_eq!(state.right_drawer, RightDrawerMode::ChatInfo);
    escape(&mut state);
    assert_eq!(state.right_drawer, RightDrawerMode::Closed);
    assert!(state.active_chat_id.is_some());
    escape(&mut state);
    assert!(state.active_chat_id.is_none());
}

#[test]
fn escape_clears_chat_search_without_leaving_the_active_chat() {
    let mut state = demo_state("escape-chat-search");
    let active = state.active_chat_id.clone();
    let text = "atlas search regression sample";
    let sent = send_text(&mut state, text);
    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::SearchInChat));
    let _ = state.update(Message::SearchInChatChanged(text.into()));
    assert!(
        matches!(state.search_in_chat_status(), super::chat_search::SearchStatus::Complete(rows) if rows.iter().any(|m| m.id == sent))
    );

    let _ = state.update(Message::Shortcut(Shortcut::Escape));
    assert_eq!(state.right_drawer, RightDrawerMode::Closed);
    assert_eq!(state.active_chat_id, active);

    let _ = state.update(Message::Shortcut(Shortcut::SearchInChat));
    assert_eq!(state.right_drawer, RightDrawerMode::SearchInChat);
    assert_eq!(state.active_chat_id, active);
    assert!(state.search_in_chat_query.is_empty());
    assert!(matches!(
        state.search_in_chat_status(),
        super::chat_search::SearchStatus::Idle
    ));
}

#[test]
fn editing_through_the_draft_leaves_the_composer_alone() {
    let mut state = demo_state("edit");
    let id = send_text(&mut state, "tpyo");
    state.type_draft("half written");

    let _ = state.update(Message::Shortcut(Shortcut::EditLastMessage));
    state.type_edit("typo");
    let _ = state.update(Message::Edit(EditAction::Save));

    let edited = state.messages.iter().find(|m| m.id == id).expect("message");
    assert_eq!(edited.content, MessageContent::Text("typo".into()));
    assert!(edited.is_edited);
    assert_eq!(state.composer.text(), "half written");
}

#[test]
fn old_messages_and_a_filled_composer_do_not_open_the_editor() {
    let mut state = demo_state("edit_window");
    let id = send_text(&mut state, "recent");
    state.type_draft("draft");
    let _ = state.update(Message::Shortcut(Shortcut::EditLastIfComposerEmpty));
    assert!(state.edit_draft.is_none());

    for message in &mut state.messages {
        message.timestamp -= crate::backend::api::EDIT_WINDOW_SECS + 1;
    }
    let _ = state.update(Message::Edit(EditAction::Open(id)));
    assert!(state.edit_draft.is_none());
}

#[test]
fn a_poll_can_be_created_and_the_vote_moved() {
    let mut state = demo_state("poll");
    let compose = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };
    compose(&mut state, ComposeAction::OpenPoll);
    // Vote replacement is specific to a single-answer poll.
    compose(&mut state, ComposeAction::TogglePollMultiple);
    compose(
        &mut state,
        ComposeAction::PollQuestionChanged("Lunch?".into()),
    );
    compose(
        &mut state,
        ComposeAction::PollOptionChanged(0, "Soup".into()),
    );
    compose(
        &mut state,
        ComposeAction::PollOptionChanged(1, "Salad".into()),
    );
    compose(&mut state, ComposeAction::SubmitPoll);
    let id = last_id(&state);

    for option_index in [0, 1] {
        compose(
            &mut state,
            ComposeAction::VotePoll {
                message_id: Arc::clone(&id),
                option_index,
            },
        );
    }
    let MessageContent::Poll {
        options,
        total_votes,
        ..
    } = last_content(&state)
    else {
        panic!("expected a poll");
    };
    assert_eq!(*total_votes, 1);
    assert!(!options[0].selected_by_me && options[1].selected_by_me);
}

#[test]
fn fresh_poll_defaults_to_multiple_and_explicit_off_survives_reorder_and_send() {
    use super::compose::PollMove;
    use crate::backend::api::FeatureCommand;

    let mut state = demo_state("default-multiple-poll");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("default-multiple-poll")).unwrap();
    let chat = state
        .active_chat_id
        .clone()
        .expect("selected fictional chat");
    state.config.demo_mode = DemoMode::Live;
    state.backend = Some(backend);
    let compose = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };

    for explicit_off in [false, true] {
        compose(&mut state, ComposeAction::OpenPoll);
        assert!(state.drafts.poll.as_ref().unwrap().allow_multiple);
        compose(&mut state, ComposeAction::SubmitPoll);
        assert!(state.drafts.poll.is_some(), "invalid draft remains open");
        assert!(commands.try_recv().is_err(), "invalid draft must not send");

        compose(
            &mut state,
            ComposeAction::PollQuestionChanged("Lunch?".into()),
        );
        for (index, text) in ["Soup", "Salad"].into_iter().enumerate() {
            compose(
                &mut state,
                ComposeAction::PollOptionChanged(index, text.into()),
            );
        }
        let options = if explicit_off {
            compose(&mut state, ComposeAction::TogglePollMultiple);
            let viewport = state.drafts.poll.as_ref().unwrap().focus_viewport.clone();
            compose(
                &mut state,
                ComposeAction::MovePollOption {
                    viewport,
                    index: 1,
                    direction: PollMove::Up,
                },
            );
            ["Salad", "Soup"]
        } else {
            ["Soup", "Salad"]
        };
        assert_eq!(
            state.drafts.poll.as_ref().unwrap().allow_multiple,
            !explicit_off
        );
        assert!(
            commands.try_recv().is_err(),
            "editing and reordering must not send"
        );

        compose(&mut state, ComposeAction::SubmitPoll);
        let BackendCommand::Feature(command) = commands.try_recv().expect("explicit Send") else {
            panic!("expected a poll feature command");
        };
        let FeatureCommand::SendPoll { chat_id, poll } = *command else {
            panic!("expected intercepted poll request");
        };
        assert_eq!(chat_id, chat);
        assert_eq!(poll.question, "Lunch?");
        assert_eq!(poll.options, options);
        assert_eq!(poll.allow_multiple, !explicit_off);
        assert!(state.drafts.poll.is_none());
        assert!(
            commands.try_recv().is_err(),
            "only one request per explicit Send"
        );
    }

    compose(&mut state, ComposeAction::OpenPoll);
    assert!(state.drafts.poll.as_ref().unwrap().allow_multiple);
    compose(&mut state, ComposeAction::Cancel);
    assert!(state.drafts.poll.is_none());
    assert!(commands.try_recv().is_err(), "cancel must not send");
}

#[test]
fn event_enqueue_refusal_keeps_the_editable_draft() {
    let mut state = demo_state("event-rejected-outbox");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("event-rejected-outbox")).unwrap();
    assert!(commands.close(), "fixture must close the local outbox");
    state.config.demo_mode = DemoMode::Live;
    state.backend = Some(backend);
    for action in [
        ComposeAction::OpenEvent,
        ComposeAction::EventNameChanged("Meeting".into()),
        ComposeAction::EventDateChanged("2099-06-15".into()),
        ComposeAction::EventTimeChanged("18:00".into()),
    ] {
        let _ = state.update(Message::Compose(action));
    }
    let previous = state.drafts.event.clone().expect("editable draft");
    let _ = state.update(Message::Compose(ComposeAction::SubmitEvent));
    assert_eq!(state.drafts.event.as_ref(), Some(&previous));
    assert!(state.toast_error.is_some());
    assert!(commands.try_recv().is_err());
}

#[test]
fn optional_event_end_round_trips_through_one_explicit_local_send() {
    use crate::backend::api::FeatureCommand;
    use chrono::{Local, TimeZone};

    let mut state = demo_state("event-end-boundaries");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("event-end-boundaries")).unwrap();
    state.config.demo_mode = DemoMode::Live;
    state.backend = Some(backend);
    let active = state.active_chat_id.clone().unwrap();
    let compose = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };
    let start = Local
        .with_ymd_and_hms(2099, 6, 15, 18, 0, 0)
        .earliest()
        .unwrap()
        .timestamp();
    let bound = |day, hour| {
        Local
            .with_ymd_and_hms(2099, 6, day, hour, 30, 0)
            .earliest()
            .unwrap()
            .timestamp()
    };
    for (end_date, end_time, expected_end) in [
        ("", "", None),
        ("2099-06-15", "18:30", Some(bound(15, 18))),
        ("2099-06-16", "09:30", Some(bound(16, 9))),
    ] {
        compose(&mut state, ComposeAction::OpenEvent);
        compose(
            &mut state,
            ComposeAction::EventNameChanged("Meeting".into()),
        );
        compose(
            &mut state,
            ComposeAction::EventDateChanged("2099-06-15".into()),
        );
        compose(&mut state, ComposeAction::EventTimeChanged("18:00".into()));
        for (date, time) in [
            ("", "18:30"),
            ("2099-06-16", ""),
            ("2099-02-30", "18:30"),
            ("2099-06-15", "24:72"),
            ("2099-06-15", "17:59"),
            ("2099-06-15", "18:00"),
        ] {
            compose(&mut state, ComposeAction::EventEndDateChanged(date.into()));
            compose(&mut state, ComposeAction::EventEndTimeChanged(time.into()));
            let draft = state.drafts.event.clone().unwrap();
            state.toast_error = None;
            compose(&mut state, ComposeAction::SubmitEvent);
            assert_eq!(state.drafts.event.as_ref(), Some(&draft));
            assert!(state.toast_error.is_some());
            assert!(commands.try_recv().is_err());
        }
        compose(
            &mut state,
            ComposeAction::EventEndDateChanged(end_date.into()),
        );
        compose(
            &mut state,
            ComposeAction::EventEndTimeChanged(end_time.into()),
        );
        assert!(commands.try_recv().is_err(), "editing must not dispatch");
        compose(&mut state, ComposeAction::SubmitEvent);
        compose(&mut state, ComposeAction::SubmitEvent);
        let received = commands.try_recv().expect("one local command");
        let BackendCommand::Feature(command) = received else {
            panic!("expected event command");
        };
        let FeatureCommand::SendEvent { chat_id, event } = *command else {
            panic!("expected event");
        };
        assert_eq!(chat_id, active);
        assert_eq!((event.start_ts, event.end_ts), (start, expected_end));
        assert!(commands.try_recv().is_err());
        assert!(state.drafts.event.is_none());
    }
    compose(&mut state, ComposeAction::OpenEvent);
    compose(&mut state, ComposeAction::Cancel);
    compose(&mut state, ComposeAction::SubmitEvent);
    assert!(commands.try_recv().is_err());
}

#[test]
fn event_description_cap_blocks_dispatch_without_losing_draft() {
    use crate::backend::api::FeatureCommand;

    let mut state = demo_state("event-description-cap");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("event-description-cap")).unwrap();
    state.config.demo_mode = DemoMode::Live;
    state.backend = Some(backend);

    let compose = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };
    let draft = |state: &mut AppState, description: String| {
        for action in [
            ComposeAction::OpenEvent,
            ComposeAction::EventNameChanged("Meeting".into()),
            ComposeAction::EventDescriptionChanged(description),
            ComposeAction::EventLocationChanged("Meeting Room".into()),
            ComposeAction::EventDateChanged("2099-06-15".into()),
            ComposeAction::EventTimeChanged("18:00".into()),
        ] {
            compose(state, action);
        }
    };
    let next_event = || {
        let BackendCommand::Feature(command) = commands.try_recv().expect("one local command")
        else {
            panic!("expected a feature command");
        };
        let FeatureCommand::SendEvent { event, .. } = *command else {
            panic!("expected an event");
        };
        event
    };

    for length in [0, 2_047, 2_048] {
        let description = "a".repeat(length);
        draft(&mut state, description.clone());
        assert!(commands.try_recv().is_err(), "editing must not dispatch");
        compose(&mut state, ComposeAction::SubmitEvent);
        let expected = (length > 0).then_some(description.as_str());
        assert_eq!(next_event().description.as_deref(), expected);
        assert!(commands.try_recv().is_err());
        assert!(state.drafts.event.is_none());
    }

    // Pasting includes edge spaces, which the draft should retain verbatim.
    let raw = format!(" {} ", "a".repeat(2_049));
    draft(&mut state, raw.clone());
    let previous = state.drafts.event.clone().expect("editable event");
    assert_eq!(previous.description, raw);
    for _ in 0..2 {
        state.toast_error = None;
        compose(&mut state, ComposeAction::SubmitEvent);
        assert_eq!(
            state.drafts.event.as_ref(),
            Some(&previous),
            "2,049 description characters must remain editable"
        );
        assert!(
            state
                .toast_error
                .as_deref()
                .is_some_and(|hint| hint.contains("2,048"))
        );
        assert!(commands.try_recv().is_err());
    }

    let corrected = "a".repeat(2_048);
    compose(
        &mut state,
        ComposeAction::EventDescriptionChanged(format!(" {corrected} ")),
    );
    compose(&mut state, ComposeAction::SubmitEvent);
    compose(&mut state, ComposeAction::SubmitEvent);
    let event = next_event();
    assert_eq!(event.name, previous.name);
    assert_eq!(event.location.as_deref(), Some("Meeting Room"));
    assert_eq!(event.description.as_deref(), Some(corrected.as_str()));
    assert!(commands.try_recv().is_err());
    assert!(state.drafts.event.is_none());
    assert!(
        state.toast_error.is_none(),
        "successful retry must clear the event description error"
    );

    draft(&mut state, "Acceptable description".into());
    state.toast_error = Some("Unrelated notice".into());
    compose(&mut state, ComposeAction::SubmitEvent);
    let _ = next_event();
    assert_eq!(state.toast_error.as_deref(), Some("Unrelated notice"));
    assert!(state.drafts.event.is_none());

    draft(&mut state, "a".repeat(2_049));
    compose(&mut state, ComposeAction::SubmitEvent);
    compose(
        &mut state,
        ComposeAction::EventDescriptionChanged(corrected),
    );
    let previous = state.drafts.event.clone().expect("corrected draft");
    assert!(commands.close(), "fixture must close the local outbox");
    compose(&mut state, ComposeAction::SubmitEvent);
    assert_eq!(state.drafts.event.as_ref(), Some(&previous));
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't queue the event. Your draft is still here.")
    );
    assert!(commands.try_recv().is_err());
}

#[test]
fn event_description_cap_demo_clears_only_its_own_toast_on_insertion() {
    for unrelated in [None, Some("Unrelated notice")] {
        let mut state = demo_state("event-description-demo");
        let before = state.messages.len();
        let compose = |state: &mut AppState, action| {
            let _ = state.update(Message::Compose(action));
        };
        for action in [
            ComposeAction::OpenEvent,
            ComposeAction::EventNameChanged("Meeting".into()),
            ComposeAction::EventDateChanged("2099-06-15".into()),
            ComposeAction::EventTimeChanged("18:00".into()),
            ComposeAction::EventDescriptionChanged("a".repeat(2_049)),
            ComposeAction::SubmitEvent,
            ComposeAction::EventDescriptionChanged("a".repeat(2_048)),
        ] {
            compose(&mut state, action);
        }
        assert_eq!(state.messages.len(), before);
        if let Some(unrelated) = unrelated {
            state.toast_error = Some(unrelated.into());
        } else {
            assert!(
                state
                    .toast_error
                    .as_deref()
                    .is_some_and(|hint| hint.contains("2,048"))
            );
        }
        compose(&mut state, ComposeAction::SubmitEvent);
        assert_eq!(state.messages.len(), before + 1);
        assert_eq!(
            state.toast_error.as_deref(),
            unrelated,
            "demo insertion clears only the event description error"
        );
    }
}

#[test]
fn event_description_cap_uses_trimmed_unicode_scalars_locally() {
    let make = |description| super::compose::EventDraft {
        chat_id: ChatId::from(CHAT_MAYA),
        name: "Meeting".into(),
        description,
        location: String::new(),
        date: "2099-06-15".into(),
        time: "18:00".into(),
        end_date: String::new(),
        end_time: String::new(),
    };
    let accepted = "😀".repeat(2_048);
    let draft = make(format!("\t{accepted}\u{2003}"));
    assert_eq!(
        draft.request(0).unwrap().description.as_deref(),
        Some(accepted.as_str())
    );

    let decomposed = "e\u{0301}".repeat(1_024);
    assert!(make(decomposed.clone()).request(0).is_ok());
    assert!(make(format!("{decomposed}e")).request(0).is_err());
    assert!(make("😀".repeat(2_049)).request(0).is_err());
}

#[test]
fn events_need_a_future_start() {
    let mut state = demo_state("event");
    let compose = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };
    compose(&mut state, ComposeAction::OpenEvent);
    compose(&mut state, ComposeAction::EventNameChanged("Meetup".into()));
    compose(
        &mut state,
        ComposeAction::EventDateChanged("2000-01-01".into()),
    );
    compose(&mut state, ComposeAction::EventTimeChanged("18:00".into()));
    compose(&mut state, ComposeAction::SubmitEvent);
    assert!(state.drafts.event.is_some() && state.toast_error.is_some());

    compose(
        &mut state,
        ComposeAction::EventDateChanged("2999-01-01".into()),
    );
    compose(&mut state, ComposeAction::SubmitEvent);
    assert!(state.drafts.event.is_none());
    assert_eq!(
        last_content(&state),
        &MessageContent::Unsupported("Event: Meetup".into())
    );
}

#[test]
fn picked_contacts_are_sent_as_a_card() {
    let mut state = demo_state("contacts");
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    toggle_demo_contact(&mut state, ChatId::from(CHAT_OWEN));
    let name = state
        .library
        .contacts
        .iter()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .map(|c| c.name.to_string())
        .expect("contact");
    let count = state.messages.len();
    let stage = |state: &AppState| {
        state
            .drafts
            .contacts
            .as_ref()
            .unwrap()
            .demo_stage
            .clone()
            .unwrap()
    };
    let send = |state: &mut AppState, action| {
        let _ = state.update(Message::Compose(action));
    };
    let DemoContactStage::Pick(open) = stage(&state) else {
        panic!("expected picker");
    };
    send(&mut state, ComposeAction::SendContacts);
    send(&mut state, ComposeAction::ReviewDemoContacts(open));
    assert_eq!(state.messages.len(), count);
    let DemoContactStage::Review { ticket: old, .. } = stage(&state) else {
        panic!("expected first review");
    };
    send(
        &mut state,
        ComposeAction::BackFromDemoContactReview(old.clone()),
    );
    let DemoContactStage::Pick(open) = stage(&state) else {
        panic!("expected picker after Back");
    };
    send(&mut state, ComposeAction::ReviewDemoContacts(open));
    let DemoContactStage::Review { ticket, .. } = stage(&state) else {
        panic!("expected second review");
    };
    send(&mut state, ComposeAction::ConfirmDemoContacts(old));
    send(&mut state, ComposeAction::SendContacts);
    assert_eq!(state.messages.len(), count);
    send(
        &mut state,
        ComposeAction::ConfirmDemoContacts(ticket.clone()),
    );
    send(&mut state, ComposeAction::ConfirmDemoContacts(ticket));
    assert_eq!(state.messages.len(), count + 1);
    assert_eq!(
        last_content(&state),
        &MessageContent::Unsupported(format!("Contact: {name}"))
    );
}

#[test]
fn an_image_becomes_a_sticker_that_can_be_sent_again() {
    let mut state = demo_state("sticker");
    let source = temp_dir("sticker_source").join("picture.png");
    image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 10, 10, 255]))
        .save(&source)
        .expect("source");
    let chat = ChatId::from(CHAT_MAYA);
    let _ = state.update(Message::Compose(ComposeAction::StickerPicked(
        chat,
        Some(source),
    )));
    let sticker = state.library.stickers.first().expect("library").id.clone();
    let count = state.messages.len();
    let _ = state.update(Message::Compose(ComposeAction::SendSticker(sticker)));

    assert_eq!(state.messages.len(), count + 1);
    let MessageContent::Media { attachment, .. } = last_content(&state) else {
        panic!("expected media");
    };
    assert_eq!(attachment.kind, MediaKind::Sticker);
    assert_eq!(
        (attachment.width, attachment.height),
        (Some(512), Some(512))
    );
}

fn fake_launcher(state: &mut AppState) -> Arc<Mutex<Vec<String>>> {
    let log = Arc::new(Mutex::new(Vec::new()));
    state.set_process_launcher(Arc::new(FakeLauncher {
        missing: Vec::new(),
        pcm: vec![0; 32_000],
        log: Arc::clone(&log),
        ..FakeLauncher::default()
    }));
    log
}

#[test]
fn a_voice_note_is_recorded_encoded_and_delivered() {
    let mut state = demo_state("voice");
    let log = fake_launcher(&mut state);
    let _ = state.update(Message::Capture(CaptureAction::StartVoice));
    assert!(state.is_recording_voice());
    let _ = state.update(Message::Capture(CaptureAction::SendVoice));
    assert!(matches!(state.voice, VoiceState::Encoding { .. }));

    let clip = VoiceClip {
        path: temp_dir("voice_clip").join("clip.ogg"),
        duration_secs: 3,
        waveform: vec![10; 64],
    };
    let _ = state.update(Message::Capture(CaptureAction::VoiceEncoded(
        ChatId::from(CHAT_MAYA),
        Ok(clip),
    )));
    let MessageContent::Media { attachment, .. } = last_content(&state) else {
        panic!("expected media");
    };
    assert_eq!(attachment.kind, MediaKind::VoiceNote);
    assert_eq!(attachment.duration_secs, Some(3));
    assert!(matches!(state.voice, VoiceState::Idle));
    assert!(!log.lock().expect("log").is_empty());
}

#[test]
fn leaving_the_chat_releases_the_microphone_and_drops_a_late_photo() {
    let mut state = demo_state("release");
    fake_launcher(&mut state);
    let _ = state.update(Message::Capture(CaptureAction::StartVoice));
    let _ = state.update(Message::Capture(CaptureAction::TakePhoto));
    open(&mut state, CHAT_OWEN);
    assert!(matches!(state.voice, VoiceState::Idle));
    assert_eq!(state.camera, CameraState::Idle);

    let late = temp_dir("late_photo").join("frame.jpg");
    std::fs::write(&late, b"frame").expect("frame");
    let _ = state.update(Message::Capture(CaptureAction::PhotoTaken(
        ChatId::from(CHAT_MAYA),
        Ok(late.clone()),
    )));
    assert_eq!(state.camera, CameraState::Idle);
    assert!(!late.exists());
}

#[test]
fn being_logged_out_releases_the_microphone() {
    let mut state = demo_state("logout_release");
    fake_launcher(&mut state);
    let _ = state.update(Message::Capture(CaptureAction::StartVoice));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        AuthState::LoggedOut {
            reason: "Removed from the phone".into(),
        },
    ))));
    assert!(matches!(state.voice, VoiceState::Idle));
}

#[test]
fn a_confirmed_photo_is_sent_with_its_caption() {
    let mut state = demo_state("photo");
    fake_launcher(&mut state);
    let _ = state.update(Message::Capture(CaptureAction::TakePhoto));
    let frame = temp_dir("photo_frame").join("frame.jpg");
    std::fs::write(&frame, b"frame").expect("frame");
    let _ = state.update(Message::Capture(CaptureAction::PhotoTaken(
        ChatId::from(CHAT_MAYA),
        Ok(frame),
    )));
    let _ = state.update(Message::Capture(CaptureAction::PhotoCaptionChanged(
        " hello ".into(),
    )));
    let _ = state.update(Message::Capture(CaptureAction::SendPhoto));
    assert!(matches!(
        last_content(&state),
        MessageContent::Media { caption: Some(caption), .. } if caption == "hello"
    ));
    assert_eq!(state.camera, CameraState::Idle);
}

#[test]
fn a_selected_list_filters_the_chat_list() {
    let mut state = demo_state("lists");
    let chats = |state: &mut AppState, action| {
        let _ = state.update(Message::Chats(action));
    };
    chats(&mut state, ChatsAction::ListNameChanged("Friends".into()));
    chats(&mut state, ChatsAction::CreateList);
    let list_id = state.library.lists.first().expect("list").id.clone();
    chats(
        &mut state,
        ChatsAction::SetListMembership {
            list_id: Arc::clone(&list_id),
            chat_id: ChatId::from(CHAT_OWEN),
            member: true,
        },
    );
    chats(&mut state, ChatsAction::SelectList(Some(list_id)));
    let visible: Vec<&str> = state
        .visible_chats()
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(visible, [CHAT_OWEN]);
}

#[test]
fn saving_a_contact_renames_the_chat() {
    let mut state = demo_state("save_contact");
    let owen = ChatId::from(CHAT_OWEN);
    for action in [
        ChatsAction::OpenContactForm(Some(owen.clone())),
        ChatsAction::ContactFirstNameChanged("Sam".into()),
        ChatsAction::ContactLastNameChanged("Example".into()),
        ChatsAction::SubmitContactForm,
    ] {
        let _ = state.update(Message::Chats(action));
    }
    let chat = state.chats.iter().find(|c| c.id == owen).expect("chat");
    assert_eq!(chat.title.as_ref(), "Sam Example");
}

#[test]
fn editing_a_saved_contact_of_a_hidden_identifier_chat_prefills_its_name() {
    let mut state = demo_state("edit_lid_contact");
    let hidden = ChatId::new("100000000000001@lid");
    let seeded = state.chats[0].clone();
    state.chats.push(ChatSummary {
        id: hidden.clone(),
        title: Arc::from("Sam Example"),
        identity: PeerIdentity::Saved,
        ..seeded
    });
    state.load_contacts();

    assert_eq!(state.contact_saved(&hidden), Some(true));
    let _ = state.update(Message::Chats(ChatsAction::OpenContactForm(Some(hidden))));

    let form = state.drafts.contact_form.as_ref().expect("form");
    assert_eq!(
        (form.first_name.as_str(), form.last_name.as_str()),
        ("Sam", "Example")
    );
}

#[test]
fn the_media_index_buckets_links_from_the_chat() {
    let mut state = demo_state("media_index");
    send_text(&mut state, "see https://example.com/page.");
    let _ = state.update(Message::Chats(ChatsAction::LoadMediaIndex(ChatId::from(
        CHAT_MAYA,
    ))));
    let index = state.library.media_index.as_ref().expect("index");
    assert!(
        index
            .links
            .iter()
            .any(|link| link.url == "https://example.com/page")
    );
}

#[test]
fn channels_can_be_previewed_followed_read_and_left() {
    let mut state = demo_state("channels");
    let updates = |state: &mut AppState, action| {
        let _ = state.update(Message::Updates(action));
    };
    let count = state.channels.len();
    updates(
        &mut state,
        UpdatesAction::ChannelInviteChanged("https://whatsapp.com/channel/abc123".into()),
    );
    updates(&mut state, UpdatesAction::PreviewChannel);
    let id = state
        .library
        .channel_preview
        .as_ref()
        .expect("preview")
        .summary
        .id
        .clone();
    updates(&mut state, UpdatesAction::FollowChannel(id.clone()));
    assert_eq!(state.channels.len(), count + 1);
    updates(&mut state, UpdatesAction::OpenChannel(id.clone()));
    assert!(
        state
            .library
            .channel_feed
            .as_ref()
            .is_some_and(|feed| !feed.messages.is_empty())
    );
    updates(&mut state, UpdatesAction::UnfollowChannel(id));
    assert_eq!(state.channels.len(), count);
    assert!(state.library.channel_feed.is_none());
}

#[test]
fn a_text_status_is_listed_first() {
    let mut state = demo_state("status");
    for action in [
        UpdatesAction::OpenStatusCompose,
        UpdatesAction::StatusTextChanged("Out for a walk".into()),
        UpdatesAction::PostStatus,
    ] {
        let _ = state.update(Message::Updates(action));
    }
    assert_eq!(state.statuses[0].text_preview, "Out for a walk");
}

fn incoming_status(id: &str, timestamp: i64, seen: bool) -> StatusItem {
    StatusItem {
        id: Arc::from(id),
        author_jid: Arc::from("15550100001@s.whatsapp.net"),
        author_name: Arc::from("Maya"),
        timestamp,
        text_preview: format!("status {id}"),
        bg_color_hex: 0x103529,
        seen,
        avatar_color_idx: 0,
        has_media: false,
    }
}

fn status_ids(state: &AppState) -> Vec<&str> {
    state.statuses.iter().map(|s| s.id.as_ref()).collect()
}

#[test]
fn loaded_statuses_replace_the_list() {
    let mut state = demo_state("statuses_loaded");
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![
            incoming_status("new", 200, false),
            incoming_status("old", 100, true),
        ]),
    )));
    assert_eq!(status_ids(&state), ["new", "old"]);
}

#[test]
fn an_upserted_status_replaces_a_known_one_or_goes_first() {
    let mut state = demo_state("statuses_upserted");
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![
            incoming_status("b", 200, false),
            incoming_status("a", 100, false),
        ]),
    )));

    let mut edited = incoming_status("a", 100, false);
    edited.text_preview = "edited".to_string();
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusUpserted(Box::new(edited)),
    )));
    assert_eq!(status_ids(&state), ["b", "a"]);
    assert_eq!(state.statuses[1].text_preview, "edited");

    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusUpserted(Box::new(incoming_status("c", 300, false))),
    )));
    assert_eq!(status_ids(&state), ["c", "b", "a"]);
}

#[test]
fn opening_a_media_status_does_not_report_it_as_viewed() {
    let mut state = demo_state("statuses_media_unseen");
    let photo = StatusItem {
        has_media: true,
        ..incoming_status("p1", wacore::time::now_secs(), false)
    };
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![photo]),
    )));

    let _ = state.update(Message::SelectStatus(Arc::from("p1")));

    assert_eq!(state.active_status_id.as_deref(), Some("p1"));
    assert!(!state.statuses[0].seen);
}

#[test]
fn reloading_statuses_keeps_one_that_was_just_opened() {
    let mut state = demo_state("statuses_reload_seen");
    let now = wacore::time::now_secs();
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![incoming_status("s1", now - 120, false)]),
    )));
    let _ = state.update(Message::SelectStatus(Arc::from("s1")));
    assert!(state.statuses[0].seen);

    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![
            incoming_status("s2", now - 60, false),
            incoming_status("s1", now - 120, false),
        ]),
    )));
    assert_eq!(status_ids(&state), ["s2", "s1"]);
    assert!(!state.statuses[0].seen);
    assert!(state.statuses[1].seen);
}

#[test]
fn an_upserted_status_older_than_the_newest_lands_in_timestamp_order() {
    let mut state = demo_state("statuses_upsert_order");
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![
            incoming_status("b", 200, false),
            incoming_status("a", 100, false),
        ]),
    )));
    for (id, timestamp) in [("mid", 150), ("oldest", 50)] {
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::StatusUpserted(Box::new(incoming_status(id, timestamp, false))),
        )));
    }
    assert_eq!(status_ids(&state), ["b", "mid", "a", "oldest"]);
}

#[test]
fn opening_an_unseen_status_sends_one_seen_receipt() {
    let mut state = demo_state("statuses_seen");
    let dir = temp_dir("statuses_seen_backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::StatusesLoaded(vec![incoming_status("s1", wacore::time::now_secs(), false)]),
    )));
    while commands.try_recv().is_ok() {}

    let id: Arc<str> = Arc::from("s1");
    let _ = state.update(Message::SelectStatus(id.clone()));
    assert!(state.statuses[0].seen);
    match commands.try_recv() {
        Ok(BackendCommand::MarkStatusSeen {
            status_id,
            author_jid,
        }) => {
            assert_eq!(status_id.as_ref(), "s1");
            assert_eq!(author_jid.as_ref(), "15550100001@s.whatsapp.net");
        }
        other => panic!("expected MarkStatusSeen, got {other:?}"),
    }

    let _ = state.update(Message::CloseStatusViewer);
    let _ = state.update(Message::SelectStatus(id));
    assert!(commands.try_recv().is_err());
}

#[test]
fn unblocking_removes_the_contact_from_the_blocked_list() {
    let mut state = demo_state("blocked");
    let maya = ChatId::from(CHAT_MAYA);
    let _ = state.update(Message::ToggleBlockChat(maya.clone()));
    let _ = state.update(Message::Account(AccountAction::LoadBlocked));
    assert!(
        state
            .account
            .blocked
            .contacts()
            .iter()
            .any(|c| c.jid == maya)
    );
    let old_ticket = state.blocked_action_ticket().expect("confirmed blocklist");
    let _ = state.update(Message::Account(AccountAction::LoadBlocked));
    let ticket = state.blocked_action_ticket().expect("refreshed blocklist");
    assert_ne!(old_ticket, ticket);

    // Deliver a row click from the previous render. It must not affect even
    // the same contact in a newly confirmed snapshot.
    let _ = state.update(Message::Account(AccountAction::Unblock {
        ticket: old_ticket,
        chat_id: maya.clone(),
    }));
    assert!(
        state
            .account
            .blocked
            .contacts()
            .iter()
            .any(|c| c.jid == maya)
    );
    let _ = state.update(Message::Account(AccountAction::Unblock {
        ticket,
        chat_id: maya.clone(),
    }));
    let _ = state.update(Message::Account(AccountAction::LoadBlocked));
    assert!(
        state
            .account
            .blocked
            .contacts()
            .iter()
            .all(|c| c.jid != maya)
    );
}

#[test]
fn shortcuts_keep_working_while_the_shell_is_shown_offline() {
    for auth in [
        AuthState::Disconnected {
            reason: String::new(),
        },
        AuthState::Connecting,
        AuthState::Syncing {
            progress: 10,
            label: String::new(),
        },
    ] {
        let mut state = demo_state("offline_shortcuts");
        state.auth = auth;
        assert!(!state.chats.is_empty());
        let _ = state.update(Message::Shortcut(Shortcut::Settings));
        assert_eq!(state.nav_tab, crate::model::NavTab::Settings);
    }
}

#[test]
fn shortcuts_stay_dead_without_a_shell() {
    let mut state = demo_state("no_shell_shortcuts");
    state.auth = AuthState::LoggedOut {
        reason: String::new(),
    };
    let _ = state.update(Message::Shortcut(Shortcut::Settings));
    assert_eq!(state.nav_tab, crate::model::NavTab::Chats);
}

fn older_message(chat: &ChatId, id: &str, timestamp: i64) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: chat.clone(),
        sender_jid: Arc::from("15550100001@s.whatsapp.net"),
        sender_name: Arc::from("Maya"),
        sender_color_idx: 1,
        from_me: false,
        timestamp,
        content: MessageContent::Text("older".into()),
        receipt: ReceiptStatus::Read,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

fn state_asking_the_phone_for_older_history(
    label: &str,
) -> (AppState, async_channel::Receiver<BackendCommand>, ChatId) {
    let mut state = demo_state(label);
    state.demo_store = None;
    state.has_more_local_messages = false;
    let dir = temp_dir(label);
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    let chat = state.active_chat_id.clone().expect("open chat");
    let _ = state.update(Message::LoadOlderMessages);
    assert!(state.loading_older_messages);
    assert!(matches!(
        commands.try_recv(),
        Ok(BackendCommand::FetchOlderHistory { .. })
    ));
    (state, commands, chat)
}

fn older_history_loaded(chat: &ChatId, messages: Vec<UiMessage>) -> Message {
    Message::BackendEvent(Box::new(BackendEvent::MessagesLoaded {
        chat_id: chat.clone(),
        messages,
        has_more_local: false,
        prepend: true,
    }))
}

#[test]
fn older_history_for_another_chat_leaves_the_open_chat_waiting() {
    let (mut state, _commands, open_chat) = state_asking_the_phone_for_older_history("older_other");
    let other = ChatId::from(CHAT_OWEN);
    let before = state.messages.len();

    let _ = state.update(older_history_loaded(
        &other,
        vec![older_message(&other, "other-1", 1)],
    ));
    assert!(state.loading_older_messages);
    assert_eq!(state.messages.len(), before);

    let _ = state.update(older_history_loaded(
        &open_chat,
        vec![older_message(&open_chat, "older-1", 1)],
    ));
    assert!(!state.loading_older_messages);
    assert_eq!(state.messages.len(), before + 1);
    assert_eq!(state.messages[0].id.as_ref(), "older-1");
}

#[test]
fn an_older_history_response_without_messages_stops_the_spinner() {
    let (mut state, _commands, open_chat) = state_asking_the_phone_for_older_history("older_empty");
    let before = state.messages.len();

    let _ = state.update(older_history_loaded(&open_chat, Vec::new()));

    assert!(!state.loading_older_messages);
    assert_eq!(state.messages.len(), before);
}

#[test]
fn an_unanswered_older_history_request_stops_the_spinner_after_the_timeout() {
    let (mut state, _commands, _chat) = state_asking_the_phone_for_older_history("older_timeout");
    state.handle_spinner_tick(Instant::now() + OLDER_HISTORY_TIMEOUT - Duration::from_secs(1));
    assert!(state.loading_older_messages);

    state.handle_spinner_tick(Instant::now() + OLDER_HISTORY_TIMEOUT);
    assert!(!state.loading_older_messages);
}

#[test]
fn the_timeout_does_not_cut_short_a_page_loaded_from_local_storage() {
    let mut state = demo_state("older_local");
    state.demo_store = None;
    state.has_more_local_messages = true;
    let dir = temp_dir("older_local_backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);

    let expected = MessagePageCursor::from(&state.messages[0]);
    let _ = state.update(Message::LoadOlderMessages);
    assert!(matches!(
        commands.try_recv(),
        Ok(BackendCommand::LoadMessages { before: Some(cursor), limit, .. })
            if cursor == expected && limit == OLDER_HISTORY_PAGE_SIZE
    ));
    state.handle_spinner_tick(Instant::now() + OLDER_HISTORY_TIMEOUT * 2);

    assert!(state.loading_older_messages);
}

fn send_from_preview(state: &mut AppState, chat_id: ChatId, send_as: SendAs, path: &str) {
    let items = read_items(vec![PathBuf::from(path)], send_as);
    let _ = state.update(Message::AttachPreview(PreviewAction::Loaded {
        chat_id,
        send_as,
        items,
    }));
    let _ = state.update(Message::AttachPreview(PreviewAction::Send));
}

#[test]
fn document_menu_pick_sends_send_as_document() {
    let mut state = demo_state("attach_as_document");
    let dir = temp_dir("attach_as_document_backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    let maya = ChatId::from(CHAT_MAYA);

    send_from_preview(
        &mut state,
        maya.clone(),
        AttachKind::Document.into(),
        "/tmp/scan.jpg",
    );

    match commands.try_recv() {
        Ok(BackendCommand::SendMediaFile {
            chat_id, send_as, ..
        }) => {
            assert_eq!(chat_id, maya);
            assert_eq!(send_as, SendAs::Document);
        }
        other => panic!("expected SendMediaFile, got {other:?}"),
    }
}

#[test]
fn a_photo_picked_as_a_document_shows_as_a_document() {
    let mut state = demo_state("attach_as_document_demo");

    send_from_preview(
        &mut state,
        ChatId::from(CHAT_MAYA),
        AttachKind::Document.into(),
        "/tmp/scan.jpg",
    );

    assert!(matches!(
        &state.messages.last().expect("message").content,
        MessageContent::Media { attachment, .. }
            if attachment.kind == MediaKind::Document && attachment.mime_type == "image/jpeg"
    ));
}

#[test]
fn escape_from_edit_restores_composer_focus_without_changing_the_draft() {
    let mut state = demo_state("escape-edit-focus");
    let id = send_text(&mut state, "original");
    let active = state.active_chat_id.clone();
    state.type_draft("unsent text");
    let _ = state.update(Message::Edit(EditAction::Open(id)));
    assert!(state.edit_draft.is_some());

    let focus = state.update(Message::Shortcut(Shortcut::Escape));
    assert!(state.edit_draft.is_none());
    assert_eq!(state.active_chat_id, active);
    assert_eq!(state.composer.text(), "unsent text");
    assert_eq!(focus.units(), 1, "queue a focus operation for the composer");
}

#[test]
fn escape_from_edit_without_a_chat_does_not_queue_composer_focus() {
    let mut state = demo_state("escape-edit-no-chat");
    let id = send_text(&mut state, "original");
    let _ = state.update(Message::Edit(EditAction::Open(id)));
    assert!(state.edit_draft.is_some());
    state.active_chat_id = None;

    let focus = state.update(Message::Shortcut(Shortcut::Escape));
    assert!(state.edit_draft.is_none());
    assert_eq!(focus.units(), 0);
}

#[derive(Clone, Copy, Debug)]
enum PinLimitRoute {
    Menu,
    Shortcut,
}

fn pin_limit_route(
    state: &mut AppState,
    commands: &async_channel::Receiver<BackendCommand>,
    route: PinLimitRoute,
    target: &ChatId,
) {
    use crate::backend::api::FeatureCommand;
    use crate::model::Popup;
    use iced::keyboard::key::{Code, Physical};
    use iced::keyboard::{self, Key, Location, Modifiers};

    match route {
        PinLimitRoute::Menu => {
            let _ = state.update(Message::TogglePopup(Popup::ChatMenu));
            assert_eq!(state.popup, Popup::ChatMenu);
            // Opening the menu can fetch contact labels. Isolate the Pin action's
            // outbox from that legitimate menu-open side effect.
            while let Ok(command) = commands.try_recv() {
                assert!(
                    matches!(&command, BackendCommand::Feature(feature) if matches!(**feature, FeatureCommand::LoadContacts)),
                    "unexpected command before menu action: {command:?}"
                );
            }
            let _ = state.update(Message::PopupAction(Box::new(Message::TogglePinChat(
                target.clone(),
            ))));
            assert_eq!(state.popup, Popup::None);
        }
        PinLimitRoute::Shortcut => {
            assert_eq!(state.active_chat_id.as_ref(), Some(target));
            let key = Key::Character("p".into());
            let event = iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: Physical::Code(Code::KeyP),
                location: Location::Standard,
                modifiers: Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
                repeat: false,
                text: None,
            });
            let message = super::shortcuts::from_event(
                event,
                iced::event::Status::Ignored,
                iced::window::Id::unique(),
            )
            .expect("Ctrl+Alt+Shift+P must resolve to the existing chat pin shortcut");
            assert!(matches!(message, Message::Shortcut(Shortcut::PinChat)));
            let _ = state.update(message);
        }
    }
}

fn pin_limit_cached_ids(all: &[ChatSummary]) -> Vec<ChatId> {
    all.iter()
        .filter(|chat| chat.is_pinned && chat.in_active_chat_pin_scope())
        .map(|chat| chat.id.clone())
        .collect()
}

fn pin_limit_stamp(state: &AppState) -> crate::model::ChatPinStamp {
    state
        .backend
        .as_ref()
        .unwrap()
        .account_session
        .next_pin_stamp()
        .unwrap()
}

fn pin_limit_load(state: &mut AppState, chats: Vec<ChatSummary>, all: &[ChatSummary]) {
    let pin_stamp = Some(pin_limit_stamp(state));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatsLoaded {
        chats,
        archived_count: 0,
        total_unread: 1,
        active_pinned_chat_ids: Some(pin_limit_cached_ids(all)),
        pin_stamp,
    })));
}

fn pin_limit_take_request(
    commands: &async_channel::Receiver<BackendCommand>,
    target: &ChatId,
    expected_pinned: bool,
) -> (
    crate::model::ChatPinTicket,
    async_channel::Sender<crate::model::ChatPinReply>,
) {
    match commands.try_recv() {
        Ok(BackendCommand::TogglePin {
            chat_id,
            pinned,
            ticket,
            reply,
        }) => {
            assert_eq!(&chat_id, target);
            assert_eq!(pinned, expected_pinned);
            (ticket, reply)
        }
        other => panic!("expected a pin action for {target}, got {other:?}"),
    }
}

fn pin_limit_take_command(
    commands: &async_channel::Receiver<BackendCommand>,
    target: &ChatId,
    expected_pinned: bool,
) -> crate::model::ChatPinTicket {
    pin_limit_take_request(commands, target, expected_pinned).0
}

fn pin_limit_settle(
    state: &mut AppState,
    chat_id: ChatId,
    pinned: bool,
    ticket: crate::model::ChatPinTicket,
    all: Option<&[ChatSummary]>,
) {
    let stamp = Some(pin_limit_stamp(state));
    let target_pinned = all
        .and_then(|rows| rows.iter().find(|chat| chat.id == chat_id))
        .map(|chat| chat.is_pinned);
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::ChatPinSettled {
            chat_id,
            pinned,
            ticket,
            reply: crate::model::ChatPinReply {
                stamp,
                active_pinned_chat_ids: all.map(pin_limit_cached_ids),
                target_pinned,
                error: None,
            },
        },
    )));
}

fn pin_limit_observe(state: &mut AppState, all: &[ChatSummary], removed_chat: Option<ChatId>) {
    let stamp = pin_limit_stamp(state);
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::ChatPinFacts {
            active_pinned_chat_ids: pin_limit_cached_ids(all),
            removed_chat,
            stamp,
        },
    )));
}

fn pin_limit_push_row(state: &mut AppState, chat: ChatSummary) {
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatUpserted(
        Box::new(chat),
    ))));
}

fn pin_limit_upsert(state: &mut AppState, chat: ChatSummary, all: &[ChatSummary]) {
    pin_limit_observe(state, all, None);
    pin_limit_push_row(state, chat);
}

fn pin_limit_rows(state: &AppState) -> Vec<(ChatId, bool)> {
    state
        .chats
        .iter()
        .map(|chat| (chat.id.clone(), chat.is_pinned))
        .collect()
}

fn pin_limit_drain(commands: &async_channel::Receiver<BackendCommand>) {
    while commands.try_recv().is_ok() {}
}

fn pin_limit_fixture(
    label: &str,
) -> (
    AppState,
    async_channel::Receiver<BackendCommand>,
    Vec<ChatSummary>,
    ChatId,
) {
    let mut state = demo_state(label);
    let mut fourth = state.active_chat().cloned().expect("selected sample chat");
    let target = fourth.id.clone();
    let mut full: Vec<_> = state
        .chats
        .iter()
        .filter(|chat| chat.id != target && !chat.is_archived && !chat.id.is_newsletter())
        .take(3)
        .cloned()
        .collect();
    assert_eq!(full.len(), 3);
    for chat in &mut full {
        chat.is_pinned = true;
        chat.unread_count = 0;
    }
    fourth.is_pinned = false;
    fourth.is_archived = false;
    fourth.unread_count = 1;
    fourth.last_message_ts = full
        .iter()
        .map(|chat| chat.last_message_ts)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    full.push(fourth);

    // Only the synthetic command channel is live; no linked device or actual bridge.
    let (backend, commands) = BackendHandle::with_command_receiver(&temp_dir(label)).unwrap();
    state.config.demo_mode = DemoMode::Live;
    backend
        .account_session
        .observe_pin_owner(state.self_identity().map(|(owner, _, _)| owner));
    state.backend = Some(backend);
    pin_limit_load(&mut state, full.clone(), &full);
    state.type_draft("leave this unsent");
    pin_limit_drain(&commands);
    (state, commands, full, target)
}

fn pin_limit_assert_denied(
    state: &mut AppState,
    commands: &async_channel::Receiver<BackendCommand>,
    route: PinLimitRoute,
    target: &ChatId,
) {
    let before = pin_limit_rows(state);
    pin_limit_route(state, commands, route, target);
    let sent = commands.try_recv().ok();
    assert_eq!(
        pin_limit_rows(state),
        before,
        "{route:?} must not change the pin set or reorder the page; outbox: {sent:?}"
    );
    assert!(sent.is_none(), "{route:?} leaked to the outbox: {sent:?}");
    assert_eq!(state.composer.text(), "leave this unsent");
    assert!(
        state
            .toast_error
            .as_deref()
            .is_some_and(|hint| hint.contains("three") && hint.to_lowercase().contains("unpin")),
        "the local feedback should explain the limit and how to free a slot: {:?}",
        state.toast_error
    );
}

#[test]
fn pin_chat_limit_blocks_fourth_from_menu_and_keyboard_without_reordering_or_sending() {
    for route in [PinLimitRoute::Menu, PinLimitRoute::Shortcut] {
        let (mut state, commands, _, target) = pin_limit_fixture("pin-limit-fourth");
        pin_limit_assert_denied(&mut state, &commands, route, &target);
    }
}

#[test]
fn pin_chat_limit_is_not_reopened_by_a_filtered_page_and_remote_unpin_reopens_it() {
    use crate::model::ChatFilter;

    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-filter");
    let _ = state.update(Message::SelectChatFilter(ChatFilter::Unread));
    let fourth = full.last().expect("fourth chat").clone();
    pin_limit_load(&mut state, vec![fourth], &full);
    pin_limit_drain(&commands);
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Shortcut, &target);

    // The phone unpins a row that the active filter still hides.
    full[0].is_pinned = false;
    pin_limit_upsert(&mut state, full[0].clone(), &full);
    pin_limit_load(
        &mut state,
        vec![full.last().expect("fourth chat").clone()],
        &full,
    );
    pin_limit_drain(&commands);

    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &target);
    let _ = pin_limit_take_command(&commands, &target, true);
    assert!(commands.try_recv().is_err());
    assert!(!state.active_chat().unwrap().is_pinned);
    assert_eq!(state.composer.text(), "leave this unsent");
}

#[test]
fn pin_chat_limit_does_not_block_unpin_and_a_confirmed_slot_can_be_used() {
    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-free-slot");
    let first = full[0].id.clone();
    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &first);
    let unpin_ticket = pin_limit_take_command(&commands, &first, false);
    assert!(commands.try_recv().is_err());
    assert!(
        !state
            .chats
            .iter()
            .find(|chat| chat.id == first)
            .unwrap()
            .is_pinned
    );

    // The unpin still uses the existing immediate UI update; an available quota
    // slot is not known until the actor confirms the cache change.
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    full[0].is_pinned = false;
    pin_limit_upsert(&mut state, full[0].clone(), &full);
    pin_limit_settle(&mut state, first, false, unpin_ticket, Some(&full));
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    let pin_ticket = pin_limit_take_command(&commands, &target, true);
    assert!(commands.try_recv().is_err());
    assert!(!state.active_chat().unwrap().is_pinned);
    assert_eq!(state.chats.iter().filter(|chat| chat.is_pinned).count(), 2);

    full.last_mut().unwrap().is_pinned = true;
    pin_limit_upsert(&mut state, full.last().unwrap().clone(), &full);
    pin_limit_settle(&mut state, target, true, pin_ticket, Some(&full));
    assert!(state.active_chat().unwrap().is_pinned);
    assert_eq!(state.chats.iter().filter(|chat| chat.is_pinned).count(), 3);
    assert_eq!(state.composer.text(), "leave this unsent");
}

#[test]
fn pin_chat_limit_unknown_snapshot_does_not_imply_capacity_but_allows_unpin() {
    let (mut state, commands, full, target) = pin_limit_fixture("pin-limit-unknown");
    let pin_stamp = Some(pin_limit_stamp(&state));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatsLoaded {
        chats: vec![full.last().unwrap().clone()],
        archived_count: 0,
        total_unread: 1,
        active_pinned_chat_ids: None,
        pin_stamp,
    })));
    pin_limit_drain(&commands);

    let before = pin_limit_rows(&state);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    assert_eq!(pin_limit_rows(&state), before);
    assert!(commands.try_recv().is_err());
    assert_eq!(
        state.toast_error.as_deref(),
        Some(crate::model::CHAT_PIN_SYNC_NOTICE)
    );

    pin_limit_push_row(&mut state, full[0].clone());
    let first = full[0].id.clone();
    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &first);
    let _ = pin_limit_take_command(&commands, &first, false);
    assert!(commands.try_recv().is_err());
    assert_eq!(state.composer.text(), "leave this unsent");
}

#[test]
fn pin_chat_limit_pending_request_reserves_capacity_and_failure_releases_it() {
    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-pending");
    let other = full[0].id.clone();
    full[0].is_pinned = false;
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);

    // Two committed plus one pending. Neither a fresh page nor another
    // activation of the pending row opens a slot or changes the visible order.
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    let first = pin_limit_take_command(&commands, &target, true);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    assert!(commands.try_recv().is_err());
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Menu, &other);

    pin_limit_settle(&mut state, target.clone(), true, first.clone(), Some(&full));
    let before = pin_limit_rows(&state);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    let retry = pin_limit_take_command(&commands, &target, true);
    // A duplicate failure from before this retry must not free the retry's slot.
    pin_limit_settle(&mut state, target.clone(), true, first, Some(&full));
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Menu, &other);
    pin_limit_settle(&mut state, target, true, retry, Some(&full));
    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &other);
    let _ = pin_limit_take_command(&commands, &other, true);
    assert_eq!(pin_limit_rows(&state), before);
    assert!(commands.try_recv().is_err());
}

#[test]
fn pin_chat_limit_remote_overflow_is_observed_without_rewriting_any_pins() {
    let (mut state, commands, mut full, _) = pin_limit_fixture("pin-limit-remote-overflow");
    let mut extra = full.last().unwrap().clone();
    extra.id = ChatId::from("15550001234@s.whatsapp.net");
    extra.is_pinned = true;
    full.push(extra.clone());
    pin_limit_upsert(&mut state, extra, &full);
    assert_eq!(state.chats.iter().filter(|chat| chat.is_pinned).count(), 4);
    assert!(commands.try_recv().is_err());
}

#[test]
fn pin_chat_limit_old_unpin_settle_cannot_consume_a_repin_reservation() {
    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-repin");
    let same_row = full[0].id.clone();
    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &same_row);
    let old_unpin = pin_limit_take_command(&commands, &same_row, false);

    // The store upsert is delivered before the old unpin's settlement.
    full[0].is_pinned = false;
    pin_limit_upsert(&mut state, full[0].clone(), &full);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &same_row);
    let _repin = pin_limit_take_command(&commands, &same_row, true);

    pin_limit_settle(&mut state, same_row, false, old_unpin, Some(&full));
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Shortcut, &target);
}

#[test]
fn pin_chat_limit_removed_rows_old_settle_cannot_free_a_reappeared_rows_pin() {
    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-reappeared");
    full[0].is_pinned = false;
    let reappeared = full[0].clone();
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);

    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &reappeared.id);
    let old_pin = pin_limit_take_command(&commands, &reappeared.id, true);

    pin_limit_observe(&mut state, &full, Some(reappeared.id.clone()));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatRemoved(
        reappeared.id.clone(),
    ))));
    pin_limit_upsert(&mut state, reappeared.clone(), &full);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Menu, &reappeared.id);
    let _replacement = pin_limit_take_command(&commands, &reappeared.id, true);

    pin_limit_settle(&mut state, reappeared.id, true, old_pin, Some(&full));
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Shortcut, &target);
}

#[test]
fn pin_chat_limit_owner_a_b_a_ignores_old_settlement_snapshot_and_pin_fact() {
    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-owner-epoch");
    let other = full[0].id.clone();
    full[0].is_pinned = false;
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);

    let owner_a = state.self_identity().unwrap().0.to_owned();
    let old_stamp = pin_limit_stamp(&state);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    let old_ticket = pin_limit_take_command(&commands, &target, true);
    let backend = state.backend.as_ref().unwrap().clone();
    assert!(backend.account_session.accepts_chat_pin_ticket(&old_ticket));

    for owner in ["15550009999@s.whatsapp.net", owner_a.as_str()] {
        backend.account_session.observe_pin_owner(Some(owner));
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::Connected {
                self_jid: Arc::from(owner),
                self_name: "Synthetic account".into(),
                self_about: String::new(),
            },
        ))));
    }
    assert!(!backend.account_session.accepts_chat_pin_ticket(&old_ticket));
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    let new_ticket = pin_limit_take_command(&commands, &target, true);
    assert!(backend.account_session.accepts_chat_pin_ticket(&new_ticket));

    // Old A appears identical by JID but these packets predate B and the fresh A.
    pin_limit_settle(&mut state, target.clone(), true, old_ticket, Some(&[]));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatsLoaded {
        chats: full.clone(),
        archived_count: 0,
        total_unread: 1,
        active_pinned_chat_ids: Some(Vec::new()),
        pin_stamp: Some(old_stamp.clone()),
    })));
    let _ = state.update(Message::BackendEvent(Box::new(
        BackendEvent::ChatPinFacts {
            active_pinned_chat_ids: Vec::new(),
            removed_chat: Some(full[1].id.clone()),
            stamp: old_stamp,
        },
    )));
    pin_limit_drain(&commands);
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Menu, &other);
}

#[test]
fn pin_chat_limit_full_outbox_reserves_nothing() {
    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-full-outbox");
    full[0].is_pinned = false;
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);
    let backend = state.backend.as_ref().unwrap().clone();
    for _ in 0..commands.capacity().expect("bounded fixture receiver") {
        assert!(backend.try_send(BackendCommand::RequestMemoryStats));
    }
    let before = pin_limit_rows(&state);
    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    assert_eq!(pin_limit_rows(&state), before);
    assert!(!state.chat_pin_requests.contains_key(&target));
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't pin this chat. Try again.")
    );
    while let Ok(command) = commands.try_recv() {
        assert!(matches!(command, BackendCommand::RequestMemoryStats));
    }

    pin_limit_route(&mut state, &commands, PinLimitRoute::Shortcut, &target);
    let _ = pin_limit_take_command(&commands, &target, true);
}

#[test]
fn pin_chat_limit_task_reply_reconciles_the_row_while_idle() {
    use crate::model::ChatPinReply;
    use futures::StreamExt;

    let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-idle-reply");
    full[0].is_pinned = false;
    pin_limit_load(&mut state, full.clone(), &full);
    pin_limit_drain(&commands);

    // This ordinary page was produced before the dedicated reply, but the
    // independently delivered reply will be handled first.
    let delayed_stamp = pin_limit_stamp(&state);
    let mut delayed_page = full.clone();
    let delayed_ids = pin_limit_cached_ids(&full);
    let other_id = delayed_page[0].id.clone();
    delayed_page[0].unread_count = 7;
    let task = state.update(Message::TogglePinChat(target.clone()));
    let (_, reply) = pin_limit_take_request(&commands, &target, true);
    let before = pin_limit_rows(&state);
    assert!(!state.active_chat().unwrap().is_pinned);
    assert!(state.chat_pin_requests.contains_key(&target));

    full.last_mut().unwrap().is_pinned = true;
    reply
        .try_send(ChatPinReply {
            stamp: Some(pin_limit_stamp(&state)),
            active_pinned_chat_ids: Some(pin_limit_cached_ids(&full)),
            target_pinned: Some(true),
            error: None,
        })
        .unwrap();

    // Deliver only the Iced task result. No actor upsert, page, or user input
    // is delivered between the queued command and its acknowledgement.
    let mut stream = iced_test::runtime::task::into_stream(task).expect("waiting reply task");
    let message = futures::executor::block_on(async {
        while let Some(action) = stream.next().await {
            if let iced_test::runtime::Action::Output(message) = action
                && matches!(&message, Message::BackendEvent(event) if matches!(event.as_ref(), BackendEvent::ChatPinSettled { .. }))
            {
                return message;
            }
        }
        panic!("pin reply task did not produce a settlement");
    });
    assert_eq!(pin_limit_rows(&state), before);
    let _ = state.update(message);
    assert!(state.active_chat().unwrap().is_pinned);
    assert_eq!(state.chats[0].id, target);
    assert!(!state.chat_pin_requests.contains_key(&target));

    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::ChatsLoaded {
        chats: delayed_page,
        archived_count: 0,
        total_unread: 7,
        active_pinned_chat_ids: Some(delayed_ids),
        pin_stamp: Some(delayed_stamp),
    })));
    pin_limit_drain(&commands);
    assert!(state.active_chat().unwrap().is_pinned);
    assert_eq!(state.chats[0].id, target);
    assert_eq!(state.total_unread, 7);
    assert_eq!(
        state
            .chats
            .iter()
            .find(|chat| chat.id == other_id)
            .unwrap()
            .unread_count,
        7,
    );
    pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Menu, &other_id);
}

#[test]
fn pin_chat_limit_full_outbox_unpin_keeps_row_and_can_retry() {
    let (mut state, commands, full, _) = pin_limit_fixture("pin-limit-unpin-full");
    let target = full[0].id.clone();
    let backend = state.backend.as_ref().unwrap().clone();
    for _ in 0..commands.capacity().expect("bounded fixture receiver") {
        assert!(backend.try_send(BackendCommand::RequestMemoryStats));
    }
    let before = pin_limit_rows(&state);
    let _ = state.update(Message::TogglePinChat(target.clone()));
    assert_eq!(pin_limit_rows(&state), before);
    assert!(!state.chat_pin_requests.contains_key(&target));
    assert_eq!(
        state.toast_error.as_deref(),
        Some("Couldn't unpin this chat. Try again.")
    );
    while let Ok(command) = commands.try_recv() {
        assert!(matches!(command, BackendCommand::RequestMemoryStats));
    }

    let _ = state.update(Message::TogglePinChat(target.clone()));
    let _ = pin_limit_take_command(&commands, &target, false);
    assert!(
        !state
            .chats
            .iter()
            .find(|chat| chat.id == target)
            .unwrap()
            .is_pinned
    );
    assert_eq!(state.composer.text(), "leave this unsent");
}

#[test]
fn pin_chat_limit_later_unrelated_observation_keeps_earlier_reliable_pin() {
    for complete_observation in [false, true] {
        let (mut state, commands, mut full, target) = pin_limit_fixture("pin-limit-unrelated-fact");
        full[0].is_pinned = false;
        let other = full[0].id.clone();
        pin_limit_load(&mut state, full.clone(), &full);
        pin_limit_drain(&commands);

        let _ = state.update(Message::TogglePinChat(target.clone()));
        let ticket = pin_limit_take_command(&commands, &target, true);
        full.last_mut().unwrap().is_pinned = true;
        let reply = crate::model::ChatPinReply {
            stamp: Some(pin_limit_stamp(&state)),
            active_pinned_chat_ids: Some(pin_limit_cached_ids(&full)),
            target_pinned: Some(true),
            error: None,
        };

        // A's ordinary upsert and page are both lost. A later event for B is
        // either metadata-only, or starts with a full SQLite pin sample.
        let mut unrelated = full[1].clone();
        unrelated.unread_count = 7;
        if complete_observation {
            pin_limit_upsert(&mut state, unrelated.clone(), &full);
        } else {
            pin_limit_push_row(&mut state, unrelated.clone());
        }
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::ChatPinSettled {
                chat_id: target.clone(),
                pinned: true,
                ticket,
                reply,
            },
        )));
        pin_limit_assert_denied(&mut state, &commands, PinLimitRoute::Menu, &other);
        assert!(state.active_chat().unwrap().is_pinned);
        assert!(!state.chat_pin_requests.contains_key(&target));
        assert_eq!(
            state
                .chats
                .iter()
                .find(|chat| chat.id == unrelated.id)
                .unwrap()
                .unread_count,
            7,
        );
    }
}

fn toggle_demo_contact(state: &mut AppState, jid: ChatId) {
    let Some(DemoContactStage::Pick(ticket)) = state
        .drafts
        .contacts
        .as_ref()
        .and_then(|p| p.demo_stage.clone())
    else {
        panic!("known fictional picker expected");
    };
    let _ = state.update(Message::Compose(ComposeAction::ToggleDemoContact {
        ticket,
        jid,
    }));
}

fn demo_contact_review_ticket(state: &mut AppState) -> iced::widget::Id {
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    toggle_demo_contact(state, ChatId::from(CHAT_OWEN));
    let Some(DemoContactStage::Pick(open)) = state
        .drafts
        .contacts
        .as_ref()
        .and_then(|p| p.demo_stage.clone())
    else {
        panic!("known fictional picker expected");
    };
    let _ = state.update(Message::Compose(ComposeAction::ReviewDemoContacts(open)));
    let Some(DemoContactStage::Review { ticket, .. }) = state
        .drafts
        .contacts
        .as_ref()
        .and_then(|p| p.demo_stage.clone())
    else {
        panic!("known fictional review expected");
    };
    ticket
}

#[test]
fn demo_contact_review_cannot_survive_foreign_owner_round_trip() {
    let mut state = demo_state("contact-demo-owner-roundtrip");
    let count = state.messages.len();
    let original = state.auth.clone();
    let stale = demo_contact_review_ticket(&mut state);
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        AuthState::Connected {
            self_jid: Arc::from("15550100099@s.whatsapp.net"),
            self_name: "Another fictional fixture".into(),
            self_about: String::new(),
        },
    ))));
    assert!(state.drafts.contacts.is_none());
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    assert!(
        state.drafts.contacts.is_none(),
        "foreign owner cannot mint demo review"
    );
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(
        stale.clone(),
    )));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        original,
    ))));
    let fresh = demo_contact_review_ticket(&mut state);
    let _ = state.update(Message::Compose(ComposeAction::BackFromDemoContactReview(
        stale.clone(),
    )));
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(stale)));
    assert!(matches!(
        state.drafts.contacts.as_ref().and_then(|p| p.demo_stage.as_ref()),
        Some(DemoContactStage::Review { ticket, .. }) if ticket == &fresh
    ));
    assert_eq!(state.messages.len(), count);
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(fresh)));
    assert_eq!(state.messages.len(), count + 1);
    assert_eq!(
        state.messages.last().unwrap().sender_jid.as_ref(),
        super::demo_seed::DEMO_SELF_JID
    );
    assert!(state.backend.is_none());
}

#[test]
fn demo_contact_mixed_backend_or_missing_store_never_uses_legacy_send() {
    let mut state = demo_state("contact-demo-mixed-backend");
    let before = state.messages.len();
    let stale = demo_contact_review_ticket(&mut state);
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("contact-demo-mixed-no-dispatch")).unwrap();
    state.backend = Some(backend);
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(stale)));
    assert!(state.drafts.contacts.is_none());
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    assert!(state.drafts.contacts.is_none());
    state.config.demo_mode = DemoMode::Live;
    assert!(state.demo_store.is_some());
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let _ = state.update(Message::Compose(ComposeAction::SendContacts));
    assert!(state.drafts.contacts.is_none());
    assert_eq!(state.messages.len(), before);
    assert!(
        commands.try_recv().is_err(),
        "mixed state dispatches nothing"
    );

    state.backend = None;
    state.config.demo_mode = DemoMode::DemoPairing;
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    assert!(state.drafts.contacts.is_none());
    state.config.demo_mode = DemoMode::DemoChats;
    state.demo_store = None;
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    assert!(
        state.drafts.contacts.is_none(),
        "a named demo mode alone grants no authority"
    );
    assert_eq!(state.messages.len(), before);
}

#[test]
fn demo_contact_unknown_fixture_or_duplicate_contact_has_no_review() {
    use crate::backend::store::phone_display_from_jid;
    let mut state = demo_state("contact-demo-invalid-row");
    let before = state.messages.len();
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let valid = ChatId::from(CHAT_OWEN);
    let unknown = ChatId::from("15550100999@s.whatsapp.net");
    let mut fake_chat = state
        .chats
        .iter()
        .find(|row| row.id == valid)
        .unwrap()
        .clone();
    fake_chat.id = unknown.clone();
    fake_chat.title = Arc::from("Unknown fictional cached row");
    let mut fake_contact = state
        .library
        .contacts
        .iter()
        .find(|row| row.jid == valid)
        .unwrap()
        .clone();
    fake_contact.jid = unknown.clone();
    fake_contact.name = Arc::clone(&fake_chat.title);
    fake_contact.phone = phone_display_from_jid(unknown.as_str()).unwrap();
    state.chats.push(fake_chat);
    state.library.contacts.push(fake_contact);
    // Even if an arbitrary row is injected into both demo store maps, its ID is
    // not part of the known populated fixture.
    let store = state.demo_store.as_mut().unwrap();
    let mut messages = store.messages_by_chat[&valid].clone();
    for message in &mut messages {
        message.chat_id = unknown.clone();
    }
    store.messages_by_chat.insert(unknown.clone(), messages);
    let mut details = store.details_by_chat[&valid].clone();
    details.chat_id = unknown.clone();
    store.details_by_chat.insert(unknown.clone(), details);
    assert!(
        !state
            .contact_candidates()
            .iter()
            .any(|row| row.jid == unknown)
    );
    toggle_demo_contact(&mut state, unknown);
    assert!(state.drafts.contacts.as_ref().unwrap().selected.is_empty());

    toggle_demo_contact(&mut state, valid.clone());
    let copy = state
        .library
        .contacts
        .iter()
        .find(|row| row.jid == valid)
        .unwrap()
        .clone();
    state.library.contacts.push(copy);
    let Some(DemoContactStage::Pick(open)) = state
        .drafts
        .contacts
        .as_ref()
        .and_then(|p| p.demo_stage.clone())
    else {
        panic!("picker");
    };
    let _ = state.update(Message::Compose(ComposeAction::ReviewDemoContacts(open)));
    assert!(
        state.drafts.contacts.is_none(),
        "duplicate current identity invalidates the picker"
    );
    assert_eq!(state.messages.len(), before);
}

#[test]
fn demo_contact_review_requires_exact_current_phone_and_unlocked_destination() {
    let mut state = demo_state("contact-demo-current-identity");
    let before = state.messages.len();
    let stale = demo_contact_review_ticket(&mut state);
    let row = state
        .library
        .contacts
        .iter_mut()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap();
    let old_phone = row.phone.clone();
    row.phone = "+1 555 019 9999".into();
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(stale)));
    assert_eq!(state.messages.len(), before);
    assert!(state.drafts.contacts.is_none());

    // A legitimate fictional rename is allowed when current roster identity
    // and saved contact agree; only the old review is invalidated.
    let renamed: Arc<str> = Arc::from("Renamed fictional contact");
    let row = state
        .library
        .contacts
        .iter_mut()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap();
    row.phone = old_phone;
    row.name = Arc::clone(&renamed);
    state
        .chats
        .iter_mut()
        .find(|c| c.id.as_str() == CHAT_OWEN)
        .unwrap()
        .title = Arc::clone(&renamed);
    let stale = demo_contact_review_ticket(&mut state);
    let dest = state.active_chat_id.clone().unwrap();
    state
        .chats
        .iter_mut()
        .find(|c| c.id == dest)
        .unwrap()
        .is_locked = true;
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(stale)));
    assert_eq!(state.messages.len(), before);
    assert!(state.drafts.contacts.is_none());

    state
        .chats
        .iter_mut()
        .find(|c| c.id == dest)
        .unwrap()
        .is_locked = false;
    let fresh = demo_contact_review_ticket(&mut state);
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(fresh)));
    assert_eq!(state.messages.len(), before + 1);
    assert_eq!(
        last_content(&state),
        &MessageContent::Unsupported(format!("Contact: {renamed}"))
    );
}

#[test]
fn coherent_live_shaped_contact_picker_still_uses_its_existing_mock_command() {
    use crate::backend::api::FeatureCommand;
    let mut state = demo_state("contact-legacy-coherent-fake");
    let before = state.messages.len();
    // Populate fictional contacts before changing to the inert live-shaped fixture.
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    let card = state
        .library
        .contacts
        .iter()
        .find(|c| c.jid.as_str() == CHAT_OWEN)
        .unwrap()
        .clone();
    state.drafts.contacts = None;
    state.demo_store = None;
    state.config.demo_mode = DemoMode::Live;
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("contact-legacy-fake-outbox")).unwrap();
    state.backend = Some(backend);
    let _ = state.update(Message::Compose(ComposeAction::OpenContactPicker));
    assert!(state.drafts.contacts.as_ref().unwrap().demo_stage.is_none());
    let _ = state.update(Message::Compose(ComposeAction::ToggleContact(
        card.jid.clone(),
    )));
    while commands.try_recv().is_ok() {}
    let _ = state.update(Message::Compose(ComposeAction::SendContacts));
    let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
    assert!(matches!(
        sent.as_slice(),
        [BackendCommand::Feature(feature)] if matches!(feature.as_ref(), FeatureCommand::SendContacts { chat_id, contacts }
            if Some(chat_id) == state.active_chat_id.as_ref() && contacts.len() == 1
                && contacts[0].name == card.name.as_ref() && contacts[0].phone == card.phone)
    ));
    assert_eq!(state.messages.len(), before);
    assert!(state.drafts.contacts.is_none());
}

#[test]
fn demo_contact_review_retires_across_route_away_even_when_active_chat_survives() {
    for nav in [
        crate::model::NavTab::Settings,
        crate::model::NavTab::Calls,
        crate::model::NavTab::Starred,
        crate::model::NavTab::Archived,
    ] {
        let mut state = demo_state("contact-demo-route-retired");
        let before = state.messages.len();
        let active = state.active_chat_id.clone();
        let stale = demo_contact_review_ticket(&mut state);
        let _ = state.update(Message::SelectNavTab(nav));
        assert!(
            state.drafts.contacts.is_none(),
            "leaving the picker visit retires its review"
        );
        assert_eq!(state.active_chat_id, active);
        let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(
            stale.clone(),
        )));
        assert_eq!(
            state.messages.len(),
            before,
            "hidden route cannot receive the simulated card"
        );
        let _ = state.update(Message::SelectNavTab(crate::model::NavTab::Chats));
        let fresh = demo_contact_review_ticket(&mut state);
        let _ = state.update(Message::Compose(ComposeAction::CancelDemoContacts(
            stale.clone(),
        )));
        let _ = state.update(Message::Compose(ComposeAction::BackFromDemoContactReview(
            stale.clone(),
        )));
        let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(stale)));
        assert!(
            matches!(state.drafts.contacts.as_ref().and_then(|p| p.demo_stage.as_ref()),
            Some(DemoContactStage::Review { ticket, .. }) if ticket == &fresh)
        );
        assert_eq!(state.messages.len(), before);
        let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(fresh)));
        assert_eq!(state.messages.len(), before + 1);
    }
}

#[test]
fn retired_demo_contact_cancel_does_not_clear_replacement_poll_or_event() {
    let mut state = demo_state("contact-demo-cancel-new-drafts");
    let before = state.messages.len();
    let stale = demo_contact_review_ticket(&mut state);
    let _ = state.update(Message::Compose(ComposeAction::CancelDemoContacts(
        stale.clone(),
    )));
    assert!(state.drafts.contacts.is_none());

    let fresh = demo_contact_review_ticket(&mut state);
    let _ = state.update(Message::Compose(ComposeAction::CancelDemoContacts(
        stale.clone(),
    )));
    assert!(
        matches!(state.drafts.contacts.as_ref().and_then(|p| p.demo_stage.as_ref()),
        Some(DemoContactStage::Review { ticket, .. }) if ticket == &fresh)
    );
    let _ = state.update(Message::Compose(ComposeAction::OpenPoll));
    assert!(state.drafts.poll.is_some());
    assert!(
        state.drafts.contacts.is_none(),
        "a higher poll draft retires contact authority"
    );
    let _ = state.update(Message::Compose(ComposeAction::CancelDemoContacts(
        stale.clone(),
    )));
    let _ = state.update(Message::Compose(ComposeAction::ConfirmDemoContacts(fresh)));
    assert!(state.drafts.poll.is_some());

    let _ = state.update(Message::Compose(ComposeAction::Cancel));
    let _ = state.update(Message::Compose(ComposeAction::OpenEvent));
    assert!(state.drafts.event.is_some());
    let _ = state.update(Message::Compose(ComposeAction::CancelDemoContacts(stale)));
    assert!(
        state.drafts.event.is_some(),
        "old contact cancel cannot clear the newer event"
    );
    assert_eq!(state.messages.len(), before);
    assert!(state.backend.is_none());
}
