use super::*;
use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{
    AppConfig, BackendCommand, DemoMode, PeerIdentity, PresenceState, ReceiptStatus, ThemeMode,
};

const SOURCE: &str = "fixture-source@s.whatsapp.net";
const GROUPS: [&str; 6] = [
    "fixture-group-a@g.us",
    "fixture-group-b@g.us",
    "fixture-group-c@g.us",
    "fixture-group-d@g.us",
    "fixture-group-e@g.us",
    "fixture-group-f@g.us",
];
const INDIVIDUALS: [&str; 4] = [
    "fixture-direct-a@s.whatsapp.net",
    "fixture-direct-b@s.whatsapp.net",
    "fixture-direct-c@s.whatsapp.net",
    "fixture-direct-d@s.whatsapp.net",
];
const SUMMARY_ONLY_GROUP: &str = "fixture-known-group-from-summary";
const UNKNOWN: &str = "fixture-unknown-kind";

fn recipient(raw: &str, is_group: bool) -> ChatSummary {
    ChatSummary {
        id: ChatId::from(raw),
        title: Arc::from(raw),
        is_group,
        is_archived: false,
        is_pinned: false,
        is_muted: false,
        mute_until_ts: None,
        is_favorite: false,
        is_locked: false,
        unread_count: 0,
        last_message_preview: String::new(),
        last_message_ts: 0,
        last_message_from_me: false,
        last_message_receipt: None,
        last_message_media_tag: None,
        presence: PresenceState::Unknown,
        avatar_path: None,
        avatar_id: None,
        identity: PeerIdentity::Unresolved,
    }
}

fn fixture(flags: &[bool]) -> (AppState, async_channel::Receiver<BackendCommand>) {
    let dir = temp_dir("forward-limit-local");
    let (mut state, _) = AppState::boot(AppConfig {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
        demo_mode: DemoMode::DemoChats,
        initial_theme: ThemeMode::Dark,
        phone_pair: None,
    });
    state.active_chat_id = Some(ChatId::from(SOURCE));
    state.chats = GROUPS
        .into_iter()
        .map(|raw| recipient(raw, true))
        .chain(INDIVIDUALS.into_iter().map(|raw| recipient(raw, false)))
        .collect();
    state.messages = flags
        .iter()
        .enumerate()
        .map(|(i, is_forwarded)| UiMessage {
            id: Arc::from(format!("fixture-message-{i}")),
            chat_id: ChatId::from(SOURCE),
            sender_jid: Arc::from(SOURCE),
            sender_name: Arc::from("Fixture sender"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1,
            content: MessageContent::Text(format!("fictional {i}")),
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: false,
            is_forwarded: *is_forwarded,
            quoted: None,
            reactions: Vec::new(),
        })
        .collect();
    // Only this recorder goes into the post-boot state. There is no worker,
    // signed-in session, live startup, or delivery path.
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fake outbox");
    state.config.demo_mode = DemoMode::Live;
    state.backend = Some(backend);
    (state, commands)
}

fn action(state: &mut AppState, action: ForwardAction) {
    let _ = state.update(Message::Forward(action));
}

fn open_fixture(state: &mut AppState) {
    let ids: Vec<_> = state.messages.iter().map(|m| m.id.clone()).collect();
    state.selection = Some(Selection {
        chat_id: ChatId::from(SOURCE),
        ids: ids.clone(),
        confirm_delete: false,
    });
    action(state, ForwardAction::Open(ids));
}

fn toggle(state: &mut AppState, id: &str) {
    action(state, ForwardAction::ToggleTarget(ChatId::from(id)));
}

fn draft(state: &AppState) -> &ForwardDraft {
    state.forward.as_ref().expect("editable picker")
}

fn assert_group_hint(state: &AppState) {
    assert!(
        state
            .toast_error
            .as_deref()
            .is_some_and(|hint| hint.contains("one group")),
        "expected a specific one-group explanation"
    );
}

fn assert_one_local_forward(
    state: &mut AppState,
    commands: &async_channel::Receiver<BackendCommand>,
    expected: &ForwardDraft,
) {
    action(state, ForwardAction::Send);
    let Ok(BackendCommand::Feature(command)) = commands.try_recv() else {
        panic!("expected one recorded local forward");
    };
    let FeatureCommand::Forward { sources, targets } = *command else {
        panic!("unexpected recorded command");
    };
    assert_eq!(sources, expected.sources);
    assert_eq!(targets, expected.targets);
    assert!(state.forward.is_none());
    assert!(state.selection.is_none());
    action(state, ForwardAction::Send);
    assert!(
        commands.try_recv().is_err(),
        "repeat submit must not enqueue"
    );
}

#[test]
fn already_forwarded_second_group_keeps_targets_and_search() {
    let (mut state, commands) = fixture(&[true]);
    open_fixture(&mut state);
    toggle(&mut state, GROUPS[0]);
    toggle(&mut state, INDIVIDUALS[0]);
    action(&mut state, ForwardAction::QueryChanged("group".to_string()));

    let before = draft(&state).clone();
    toggle(&mut state, GROUPS[1]);
    assert_eq!(
        draft(&state),
        &before,
        "second group must not alter an editable draft"
    );
    assert_group_hint(&state);
    assert!(commands.try_recv().is_err());

    toggle(&mut state, GROUPS[0]);
    toggle(&mut state, GROUPS[1]);
    assert_eq!(
        draft(&state).targets,
        [ChatId::from(INDIVIDUALS[0]), ChatId::from(GROUPS[1])]
    );
    assert_eq!(draft(&state).query, "group");
}

#[test]
fn submit_rechecks_mixed_batch_even_if_canonical_group_is_unlisted() {
    let (mut state, commands) = fixture(&[false, true]);
    open_fixture(&mut state);
    state.chats.retain(|chat| chat.id.as_str() != GROUPS[0]);
    state.chats.push(recipient(SUMMARY_ONLY_GROUP, true));
    let draft = state.forward.as_mut().expect("editable picker");
    draft.targets = [GROUPS[0], SUMMARY_ONLY_GROUP, INDIVIDUALS[0]]
        .into_iter()
        .map(ChatId::from)
        .collect();
    draft.query = "keep this search".to_string();
    let before = draft.clone();

    action(&mut state, ForwardAction::Send);
    assert!(
        state.forward.as_ref() == Some(&before),
        "invalid submit must leave the same picker editable"
    );
    assert!(state.selection.is_some());
    assert_group_hint(&state);
    assert!(
        commands.try_recv().is_err(),
        "invalid submit must not enqueue"
    );

    toggle(&mut state, SUMMARY_ONLY_GROUP);
    let valid = state.forward.as_ref().expect("corrected picker").clone();
    assert_one_local_forward(&mut state, &commands, &valid);
}

#[test]
fn unclassified_target_is_not_counted_as_an_individual() {
    let (mut state, commands) = fixture(&[true]);
    open_fixture(&mut state);
    toggle(&mut state, GROUPS[0]);
    let before = draft(&state).clone();
    toggle(&mut state, UNKNOWN);
    assert_eq!(
        draft(&state),
        &before,
        "unknown target must not be treated as direct"
    );
    assert!(
        state
            .toast_error
            .as_deref()
            .is_some_and(|hint| hint.contains("reopen")),
        "expected an explanation for an unavailable target"
    );

    // A previously known individual may disappear from the unfiltered rows
    // before Submit. Recheck without dropping the draft or sending anything.
    toggle(&mut state, INDIVIDUALS[0]);
    state
        .chats
        .retain(|chat| chat.id.as_str() != INDIVIDUALS[0]);
    let before = draft(&state).clone();
    action(&mut state, ForwardAction::Send);
    assert_eq!(
        draft(&state),
        &before,
        "unclassified target at submit is not a grant"
    );
    assert!(commands.try_recv().is_err());
    toggle(&mut state, INDIVIDUALS[0]);
    assert_eq!(draft(&state).targets, [ChatId::from(GROUPS[0])]);
}

#[test]
fn false_or_missing_forwarding_provenance_keeps_five_groups() {
    let (mut state, commands) = fixture(&[false]);
    open_fixture(&mut state);
    for group in GROUPS {
        toggle(&mut state, group);
    }
    let expected = draft(&state).clone();
    assert_eq!(expected.targets.len(), MAX_FORWARD_TARGETS);
    assert_eq!(
        expected.targets,
        GROUPS[..5]
            .iter()
            .copied()
            .map(ChatId::from)
            .collect::<Vec<_>>()
    );
    assert!(
        state
            .toast_error
            .as_deref()
            .is_some_and(|hint| hint.contains("5 chats"))
    );
    assert!(commands.try_recv().is_err());
    assert_one_local_forward(&mut state, &commands, &expected);
}

#[test]
fn already_forwarded_one_group_plus_four_individuals_remains_valid() {
    let (mut state, commands) = fixture(&[true]);
    open_fixture(&mut state);
    for id in [GROUPS[0]].into_iter().chain(INDIVIDUALS) {
        toggle(&mut state, id);
    }
    let expected = draft(&state).clone();
    assert_eq!(expected.targets.len(), MAX_FORWARD_TARGETS);
    assert!(state.toast_error.is_none());
    assert!(commands.try_recv().is_err());
    assert_one_local_forward(&mut state, &commands, &expected);
}

#[test]
fn ineligible_content_still_never_opens_a_forward_picker() {
    let (mut state, commands) = fixture(&[true]);
    state.messages[0].content = MessageContent::Revoked;
    open_fixture(&mut state);
    assert!(state.forward.is_none());
    assert!(
        state
            .toast_error
            .as_deref()
            .is_some_and(|hint| hint.contains("can't be forwarded"))
    );
    action(&mut state, ForwardAction::Send);
    assert!(commands.try_recv().is_err());
}
