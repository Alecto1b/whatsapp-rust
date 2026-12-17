use super::super::mute::MuteAction;
use super::*;
use crate::backend::BackendHandle;
use crate::backend::api::FeatureCommand;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, BulkChatAction, ChatFilter, DemoMode, ThemeMode};
use crate::state::Message;
use crate::state::shortcuts::Shortcut;
use crate::views::test_chat;
use crate::views::test_support::{click_label, demo_state_with, shows_label};
use std::sync::Arc;

const ADA: &str = "15550100001@s.whatsapp.net";
const BO: &str = "15550100002@s.whatsapp.net";
const CY: &str = "15550100003@s.whatsapp.net";
const EVE: &str = "15550100004@s.whatsapp.net";
const CREW: &str = "120363000000000001@g.us";
const NEWS: &str = "120363000000000002@newsletter";

struct Live {
    state: AppState,
    commands: async_channel::Receiver<BackendCommand>,
}

fn chat(id: &str, title: &str, last_message_ts: i64) -> ChatSummary {
    ChatSummary {
        is_group: id.ends_with("@g.us"),
        last_message_ts,
        ..test_chat(id, title)
    }
}

fn live(label: &str, chats: Vec<ChatSummary>) -> Live {
    let mut state = demo_state_with(label, ThemeMode::Light, false);
    let dir = temp_dir(&format!("{label}_backend"));
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;
    state.config.demo_mode = DemoMode::Live;
    state.chats = chats;
    Live { state, commands }
}

fn three(label: &str) -> Live {
    live(
        label,
        vec![
            chat(ADA, "Ada Quill", 300),
            chat(BO, "Bo Marsh", 200),
            chat(CY, "Cy Dune", 100),
        ],
    )
}

fn send(state: &mut AppState, action: ChatSelectionAction) {
    let _ = state.update(Message::ChatSelection(action));
}

fn event(state: &mut AppState, event: BackendEvent) {
    let _ = state.update(Message::BackendEvent(Box::new(event)));
}

fn start_with(state: &mut AppState, titles: &[&str]) {
    let _ = state.update(Message::TogglePopup(Popup::ListMenu));
    click_label(state, "Select chats");
    for title in titles {
        click_label(state, title);
    }
}

fn choose(state: &mut AppState, entry: &str) {
    let _ = state.update(Message::TogglePopup(Popup::SelectionMenu));
    click_label(state, entry);
}

fn offers(state: &mut AppState, entry: &str) -> bool {
    let _ = state.update(Message::TogglePopup(Popup::SelectionMenu));
    let shown = shows_label(state, entry);
    let _ = state.update(Message::ClosePopup);
    shown
}

fn ticked(state: &AppState) -> Vec<&str> {
    state
        .selected_chats()
        .into_iter()
        .map(|chat| chat.id.as_str())
        .collect()
}

fn sent(commands: &async_channel::Receiver<BackendCommand>) -> Vec<BackendCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

/// The batches sent. A command per chat would reload the list once for each.
fn batches(
    commands: &async_channel::Receiver<BackendCommand>,
) -> Vec<(BulkChatAction, Vec<String>)> {
    sent(commands)
        .into_iter()
        .filter_map(|command| match command {
            BackendCommand::BulkChats {
                chat_ids, action, ..
            } => Some((
                action,
                sorted(chat_ids.iter().map(|id| id.as_str().to_string())),
            )),
            BackendCommand::SetMute { .. }
            | BackendCommand::DeleteChat { .. }
            | BackendCommand::ToggleArchive { .. }
            | BackendCommand::MarkChatRead { .. } => panic!("one command per chat: {command:?}"),
            BackendCommand::Feature(feature) => {
                assert!(
                    !matches!(*feature, FeatureCommand::MarkUnread { .. }),
                    "one command per chat"
                );
                None
            }
            _ => None,
        })
        .collect()
}

fn batch(action: BulkChatAction, ids: &[&str]) -> (BulkChatAction, Vec<String>) {
    (action, ids.iter().map(ToString::to_string).collect())
}

fn sorted(ids: impl Iterator<Item = String>) -> Vec<String> {
    let mut ids: Vec<String> = ids.collect();
    ids.sort();
    ids
}

#[test]
fn rows_are_ticked_instead_of_opened_until_the_selection_is_cancelled() {
    let Live { mut state, .. } = three("select_rows");

    start_with(&mut state, &[]);
    assert!(shows_label(&state, "0 selected"));
    assert!(!shows_label(&state, "Unread"), "filters stay hidden");

    click_label(&mut state, "Ada Quill");
    click_label(&mut state, "Bo Marsh");
    assert!(shows_label(&state, "2 selected"));
    assert_eq!(state.active_chat_id, None);

    click_label(&mut state, "Ada Quill");
    assert_eq!(ticked(&state), [BO]);

    send(&mut state, ChatSelectionAction::Cancel);
    assert!(shows_label(&state, "Unread"));
    click_label(&mut state, "Ada Quill");
    assert_eq!(state.active_chat_id, Some(ChatId::from(ADA)));
}

#[test]
fn archive_reaches_only_the_ticked_chats_after_the_list_moves_and_is_filtered() {
    let Live {
        mut state,
        commands,
    } = three("select_delete_moving");
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);

    event(
        &mut state,
        BackendEvent::ChatUpserted(Box::new(chat(CY, "Cy Dune", 900))),
    );
    event(
        &mut state,
        BackendEvent::ChatsLoaded {
            chats: vec![
                chat(EVE, "Eve Stone", 950),
                chat(CY, "Cy Dune", 900),
                chat(ADA, "Ada Quill", 300),
            ],
            archived_count: 0,
            total_unread: 0,
        },
    );
    let _ = sent(&commands);

    choose(&mut state, "Archive chats");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::SetArchived(true), &[ADA, BO])]
    );
    assert!(state.chat_selection.is_none());
    assert!(state.chats.iter().any(|chat| chat.id.as_str() == EVE));
}

#[test]
fn a_chat_deleted_elsewhere_cancels_the_mute_dialog_and_does_not_come_back_ticked() {
    let Live {
        mut state,
        commands,
    } = three("select_removed");
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    choose(&mut state, "Mute notifications");
    event(&mut state, BackendEvent::ChatRemoved(ChatId::from(BO)));
    event(
        &mut state,
        BackendEvent::ChatUpserted(Box::new(chat(BO, "Bo Marsh", 999))),
    );
    assert_eq!(ticked(&state), [ADA]);
    assert!(state.library.dialog.is_none());
    assert!(batches(&commands).is_empty());
}

#[test]
fn selecting_excludes_channels_but_supports_groups_and_direct_chats() {
    let Live {
        mut state,
        commands,
    } = live(
        "select_group",
        vec![
            chat(ADA, "Ada Quill", 300),
            chat(CREW, "Night Crew", 200),
            chat(NEWS, "Tide Times", 100),
        ],
    );
    start_with(&mut state, &["Ada Quill", "Night Crew"]);
    assert!(!shows_label(&state, "Tide Times"));
    assert!(offers(&mut state, "Archive chats"));
    assert!(!offers(&mut state, "Delete selected chats"));
    assert!(state.confirm.is_none());
    choose(&mut state, "Archive chats");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::SetArchived(true), &[CREW, ADA])]
    );
}

#[test]
fn mark_as_read_touches_only_unread_ticks_and_then_turns_into_mark_as_unread() {
    let Live {
        mut state,
        commands,
    } = three("select_read");
    state.chats[0].unread_count = 3;
    state.chats[2].unread_count = 1;

    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    let _ = sent(&commands);
    choose(&mut state, "Mark as read");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::SetRead(true), &[ADA])]
    );
    assert!(state.chat_selection.is_none());

    assert_eq!(state.chats[0].unread_count, 3, "not acknowledged yet");
    event(
        &mut state,
        BackendEvent::ChatUpserted(Box::new(chat(ADA, "Ada Quill", 300))),
    );
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    choose(&mut state, "Mark as unread");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::SetRead(false), &[ADA, BO])]
    );
    assert_eq!(state.chats[2].unread_count, 1, "never ticked");
}

#[test]
fn muting_a_mixed_selection_asks_once_and_unmuting_does_not_ask() {
    let Live {
        mut state,
        commands,
    } = three("select_mute");
    state.chats[0].is_muted = true;
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    let _ = sent(&commands);
    choose(&mut state, "Mute notifications");
    assert!(shows_label(&state, "Mute selected chats for..."));
    click_label(&mut state, "Cancel");
    assert_eq!(ticked(&state), [ADA, BO]);
    assert!(batches(&commands).is_empty());

    choose(&mut state, "Mute notifications");
    click_label(&mut state, "Always");
    click_label(&mut state, "Mute");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::Mute(ChatMute::Always), &[ADA, BO])]
    );
    assert!(!state.chats[1].is_muted);
    event(
        &mut state,
        BackendEvent::ChatUpserted(Box::new(ChatSummary {
            is_muted: true,
            ..chat(BO, "Bo Marsh", 200)
        })),
    );
    assert!(state.chat_selection.is_none());

    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    choose(&mut state, "Unmute notifications");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::Mute(ChatMute::Off), &[ADA, BO])]
    );
    assert_eq!(state.library.dialog, None);
    assert!(state.chat_selection.is_none());
}

#[test]
fn a_chat_archived_elsewhere_stays_ticked_and_is_not_toggled_back() {
    let Live {
        mut state,
        commands,
    } = three("select_archive");
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);

    let archived = ChatSummary {
        is_archived: true,
        ..chat(BO, "Bo Marsh", 200)
    };
    event(&mut state, BackendEvent::ChatUpserted(Box::new(archived)));
    assert!(shows_label(&state, "2 selected"));
    let _ = sent(&commands);
    choose(&mut state, "Archive chats");

    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::SetArchived(true), &[ADA])]
    );
    assert!(state.chat_selection.is_none());
}

#[test]
fn escape_and_leaving_the_chat_list_end_the_selection_and_its_dialog() {
    let Live { mut state, .. } = three("select_leave");

    start_with(&mut state, &["Ada Quill"]);
    let _ = state.update(Message::Shortcut(Shortcut::Escape));
    assert!(state.chat_selection.is_none());

    start_with(&mut state, &["Ada Quill"]);
    choose(&mut state, "Mute notifications");
    let _ = state.update(Message::SelectNavTab(NavTab::Status));
    assert!(state.library.dialog.is_none());
    let _ = state.update(Message::SelectNavTab(NavTab::Chats));
    assert!(state.chat_selection.is_none());
}

#[test]
fn a_window_resize_ends_the_selection_unless_a_dialog_is_above_it() {
    let Live { mut state, .. } = three("select_resize");
    let _ = state.update(Message::WindowResized(1200.0, 800.0));

    start_with(&mut state, &["Ada Quill"]);
    let _ = state.update(Message::WindowResized(1200.0, 800.0));
    assert_eq!(ticked(&state), [ADA], "same size");
    choose(&mut state, "Mute notifications");
    let _ = state.update(Message::WindowResized(1100.0, 800.0));
    assert_eq!(ticked(&state), [ADA]);

    click_label(&mut state, "Cancel");
    let _ = state.update(Message::WindowResized(1000.0, 800.0));
    assert!(state.chat_selection.is_none());
}

#[test]
fn a_ticked_chat_stays_on_screen_after_it_leaves_the_view() {
    let Live { mut state, .. } = three("select_left_view");
    state.chats[0].unread_count = 1;
    state.chats[1].unread_count = 1;
    state.chat_filter = ChatFilter::Unread;
    start_with(&mut state, &["Ada Quill"]);

    event(
        &mut state,
        BackendEvent::ChatUpserted(Box::new(chat(ADA, "Ada Quill", 300))),
    );
    assert!(shows_label(&state, "Ada Quill"), "read elsewhere");
    assert!(!shows_label(&state, "Cy Dune"), "never ticked");

    state.chat_filter = ChatFilter::All;
    state.search_query = "marsh".to_string();
    assert!(shows_label(&state, "Ada Quill"), "outside the search");

    state.search_query.clear();
    let archived = ChatSummary {
        is_archived: true,
        ..chat(ADA, "Ada Quill", 300)
    };
    event(&mut state, BackendEvent::ChatUpserted(Box::new(archived)));
    assert!(shows_label(&state, "Ada Quill"), "archived elsewhere");
}

#[test]
fn removing_the_account_ends_the_selection() {
    let Live { mut state, .. } = three("select_account_removed");
    start_with(&mut state, &["Ada Quill"]);

    event(&mut state, BackendEvent::AccountRemoved);

    assert!(state.chat_selection.is_none());
}

#[test]
fn the_menu_closes_when_the_last_ticked_chat_goes_away() {
    let Live { mut state, .. } = three("select_menu_empty");
    start_with(&mut state, &["Ada Quill"]);
    let _ = state.update(Message::TogglePopup(Popup::SelectionMenu));

    event(&mut state, BackendEvent::ChatRemoved(ChatId::from(ADA)));
    assert_eq!(state.popup, Popup::None);

    click_label(&mut state, "Bo Marsh");
    assert!(!shows_label(&state, "Archive chat"));
}

#[test]
fn locked_chats_are_neither_listed_nor_ticked() {
    let Live { mut state, .. } = three("select_locked");
    state.chats[1].is_locked = true;

    start_with(&mut state, &["Ada Quill"]);
    assert!(!shows_label(&state, "Bo Marsh"));
    send(&mut state, ChatSelectionAction::Toggle(ChatId::from(BO)));
    assert_eq!(ticked(&state), [ADA]);

    let locked = ChatSummary {
        is_locked: true,
        ..chat(ADA, "Ada Quill", 300)
    };
    event(&mut state, BackendEvent::ChatUpserted(Box::new(locked)));
    assert!(ticked(&state).is_empty());
}

#[test]
fn a_stale_mute_cannot_apply_after_reopening_the_dialog() {
    let Live {
        mut state,
        commands,
    } = three("select_mute_stale");
    start_with(&mut state, &["Ada Quill"]);
    choose(&mut state, "Mute notifications");
    let Some(LibraryDialog::Mute(MuteDialog {
        target: MuteTarget::Selection(stale),
        ..
    })) = state.library.dialog.clone()
    else {
        panic!("mute selection")
    };
    click_label(&mut state, "Cancel");
    choose(&mut state, "Mute notifications");
    let _ = state.update(Message::Mute(MuteAction::ConfirmSelection(stale)));
    let _ = state.update(Message::Mute(MuteAction::Confirm));
    assert!(batches(&commands).is_empty());
    assert!(state.library.dialog.is_some());
    click_label(&mut state, "Always");
    click_label(&mut state, "Mute");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::Mute(ChatMute::Always), &[ADA])]
    );
}

#[test]
fn a_hidden_row_cannot_be_added_by_a_stale_click() {
    let Live { mut state, .. } = three("select_stale_hidden");
    state.search_query = "Ada".into();
    start_with(&mut state, &["Ada Quill"]);
    send(&mut state, ChatSelectionAction::Toggle(ChatId::from(BO)));
    assert_eq!(ticked(&state), [ADA]);
}

#[test]
fn disconnect_cancels_pending_mute() {
    let Live {
        mut state,
        commands,
    } = three("select_disconnect");
    start_with(&mut state, &["Ada Quill"]);
    choose(&mut state, "Mute notifications");
    event(
        &mut state,
        BackendEvent::AuthChanged(crate::model::AuthState::Connecting),
    );
    assert!(state.library.dialog.is_none());
    assert!(state.chat_selection.is_none());
    let _ = state.update(Message::Mute(MuteAction::Confirm));
    assert!(batches(&commands).is_empty());
}

#[test]
fn only_unlocked_direct_chats_and_groups_are_editable() {
    for id in [
        "",
        "malformed",
        "status@broadcast",
        "abc@s.whatsapp.net",
        "123:1@lid",
        "@lid",
        NEWS,
        "123--1@g.us",
        "123-@g.us",
    ] {
        assert!(!chat(id, "Test", 1).can_bulk_edit(), "{id}");
    }
    for id in [ADA, "12345@lid", CREW, "123-999@g.us"] {
        let mut row = chat(id, "Test", 1);
        assert!(row.can_bulk_edit(), "{id}");
        row.is_locked = true;
        assert!(!row.can_bulk_edit());
    }
}

#[test]
fn changing_accounts_invalidates_the_open_confirmation() {
    let Live {
        mut state,
        commands,
    } = three("select_change_account");
    start_with(&mut state, &["Ada Quill"]);
    choose(&mut state, "Mute notifications");
    event(
        &mut state,
        BackendEvent::AuthChanged(crate::model::AuthState::Connected {
            self_jid: Arc::from("15550100009@s.whatsapp.net"),
            self_name: "Other".into(),
            self_about: String::new(),
        }),
    );
    assert!(state.library.dialog.is_none());
    assert!(state.chat_selection.is_none());
    assert!(batches(&commands).is_empty());
}

#[test]
fn demo_edits_only_selected_rows_without_a_backend() {
    use crate::state::demo_seed::{CHAT_OWEN, CHAT_PRIYA};
    let mut state = demo_state_with("select_demo_archive", ThemeMode::Dark, false);
    send(&mut state, ChatSelectionAction::Start);
    send(
        &mut state,
        ChatSelectionAction::Toggle(ChatId::from(CHAT_OWEN)),
    );
    choose(&mut state, "Archive chat");
    let archived = |id: &str| {
        state
            .chats
            .iter()
            .find(|row| row.id.as_str() == id)
            .expect("chat")
            .is_archived
    };
    assert!(archived(CHAT_OWEN));
    assert!(!archived(CHAT_PRIYA));
    assert!(state.chat_selection.is_none());
}

#[test]
fn bulk_delete_is_unavailable_even_for_direct_chats() {
    let Live {
        mut state,
        commands,
    } = three("bulk_delete_disabled");
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    assert!(!offers(&mut state, "Delete selected chats"));
    assert!(state.confirm.is_none());
    assert!(state.library.dialog.is_none());
    assert!(batches(&commands).is_empty());
}

#[test]
fn closed_queue_keeps_ticks_and_prevents_optimistic_changes() {
    for (index, entry) in [
        "Mark as read",
        "Archive chats",
        "Mute notifications",
        "Unmute notifications",
    ]
    .into_iter()
    .enumerate()
    {
        let Live {
            mut state,
            commands,
        } = three(&format!("bulk_closed_{index}"));
        let muted = entry == "Unmute notifications";
        for row in &mut state.chats {
            row.unread_count = 3;
            row.is_muted = muted;
        }
        start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
        commands.close();
        choose(&mut state, entry);
        if entry == "Mute notifications" {
            click_label(&mut state, "Mute");
        }
        assert_eq!(ticked(&state), [ADA, BO], "{entry}");
        assert!(state.toast_error.is_some(), "{entry}");
        assert!(
            state
                .chats
                .iter()
                .all(|row| row.unread_count == 3 && !row.is_archived && row.is_muted == muted),
            "{entry}"
        );
    }
}

#[test]
fn a_full_queue_allows_archive_to_be_retried_without_losing_ticks() {
    let Live {
        mut state,
        commands,
    } = three("bulk_retry");
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    while !commands.is_full() {
        state.send_backend(BackendCommand::RequestMemoryStats);
    }
    choose(&mut state, "Archive chats");
    assert_eq!(ticked(&state), [ADA, BO]);
    assert!(state.toast_error.is_some());
    assert!(batches(&commands).is_empty());
    let _ = state.update(Message::DismissToast);
    choose(&mut state, "Archive chats");
    assert_eq!(
        batches(&commands),
        [batch(BulkChatAction::SetArchived(true), &[ADA, BO])]
    );
    assert!(state.chat_selection.is_none());
    assert!(
        state.chats.iter().all(|row| !row.is_archived),
        "no change before acknowledgement"
    );
}

#[test]
fn two_mutes_dispatch_one_owner_bound_request() {
    let Live {
        mut state,
        commands,
    } = three("bulk_mute_owner");
    start_with(&mut state, &["Ada Quill", "Bo Marsh"]);
    let _ = sent(&commands);
    choose(&mut state, "Mute notifications");
    click_label(&mut state, "Always");
    click_label(&mut state, "Mute");
    assert!(
        matches!(&sent(&commands)[..], [BackendCommand::BulkChats { owner, chat_ids, .. }] if owner.as_ref() == state.self_identity().expect("owner").0 && chat_ids == &[ChatId::from(ADA), ChatId::from(BO)])
    );
    assert!(state.chats.iter().all(|row| !row.is_muted));
}
