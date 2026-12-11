use super::*;
use crate::backend::chat_lock::CodeEncoding;
use crate::backend::playback::PlaybackSpeed;
use crate::model::{
    BackendEvent, CommunitySummary, ComposerMode, MessageContent, QuotedMessage, ReceiptStatus,
    StarredMessageItem, StatusItem, ThemeMode, UiMessage,
};
use crate::model::{Confirmation, RightDrawerMode};
use crate::state::calls::CallsMessage;
use crate::state::chats::{LibraryDialog, PickPurpose};
use crate::state::demo_seed::{CHAT_CLARA, CHAT_MAYA, CHAT_OWEN, CHAT_RUST_CORE};
use crate::state::playback::PlaybackState;
use crate::views::test_support::{click_label, demo_state_with, shows_label};
use std::num::NonZeroU32;
use std::sync::Arc;

const CODE: &str = "opensesame";
const ITERATIONS: u32 = 1_000;
const SALT: &[u8] = b"fictitious salt";

fn secret() -> SecretCode {
    let iterations = NonZeroU32::new(ITERATIONS).expect("iterations");
    let mut digest = vec![0; 64];
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA512,
        iterations,
        SALT,
        CODE.as_bytes(),
        &mut digest,
    );
    SecretCode {
        encoding: CodeEncoding::Utf8,
        iterations,
        salt: SALT.to_vec(),
        digest,
    }
}

fn state(label: &str) -> AppState {
    demo_state_with(label, ThemeMode::Dark, false)
}

fn send(state: &mut AppState, event: BackendEvent) {
    let _ = state.update(Message::BackendEvent(Box::new(event)));
}

fn act(state: &mut AppState, action: ChatLockAction) {
    let _ = state.update(Message::ChatLock(action));
}

/// What the bridge sends once the phone has these chats locked.
fn snapshot(state: &mut AppState, ids: &[&str], settings: ChatLockSettings) {
    let jids: HashSet<ChatId> = ids.iter().map(|id| ChatId::from(*id)).collect();
    let chats = state
        .chats
        .iter()
        .chain(state.chat_lock.chats())
        .filter(|chat| jids.contains(&chat.id))
        .map(|chat| ChatSummary {
            is_locked: true,
            ..chat.clone()
        })
        .collect();
    send(
        state,
        BackendEvent::ChatLockChanged(Box::new(ChatLockSnapshot {
            chats,
            jids,
            settings,
        })),
    );
}

fn settings(hide_entry: bool) -> ChatLockSettings {
    ChatLockSettings {
        hide_entry,
        secret_code: Some(secret()),
    }
}

fn lock(state: &mut AppState, ids: &[&str]) {
    snapshot(state, ids, settings(false));
}

async fn enter(state: &mut AppState, code: &str) {
    act(state, ChatLockAction::CodeChanged(code.to_string()));
    act(state, ChatLockAction::Submit);
    let checked = check_code(secret(), code.to_string()).await;
    act(state, checked);
}

async fn search(state: &mut AppState, query: &str) {
    let _ = state.update(Message::SearchChatsChanged(query.to_string()));
    let checked = check_search(secret(), query.to_string()).await;
    act(state, checked);
}

async fn open_folder(state: &mut AppState) {
    act(state, ChatLockAction::OpenFolder);
    enter(state, CODE).await;
}

fn title(state: &AppState, id: &str) -> Arc<str> {
    let id = ChatId::from(id);
    state
        .chats
        .iter()
        .chain(state.chat_lock.chats())
        .find(|chat| chat.id == id)
        .map(|chat| Arc::clone(&chat.title))
        .expect("chat")
}

fn listed(state: &AppState, id: &str) -> bool {
    state.chats.iter().any(|chat| chat.id.as_str() == id)
}

fn visible(state: &AppState, id: &str) -> bool {
    state
        .visible_chats()
        .iter()
        .any(|chat| chat.id.as_str() == id)
}

fn message(chat: &str, id: &str, text: &str) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: ChatId::from(chat),
        sender_jid: Arc::from(chat),
        sender_name: Arc::from("Clara"),
        sender_color_idx: 0,
        from_me: false,
        timestamp: 4_000_000_000,
        content: MessageContent::Text(text.to_string()),
        receipt: ReceiptStatus::Delivered,
        is_edited: false,
        is_starred: true,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}

#[test]
fn a_locked_chat_leaves_the_chat_list_and_its_search() {
    let mut state = state("lock-list");
    let name = title(&state, CHAT_CLARA);
    assert!(shows_label(&state, &name));

    lock(&mut state, &[CHAT_CLARA]);

    assert!(!visible(&state, CHAT_CLARA));
    assert!(!shows_label(&state, &name));
    let _ = state.update(Message::SearchChatsChanged(name.to_string()));
    assert!(!visible(&state, CHAT_CLARA));
}

#[test]
fn a_locked_archived_chat_leaves_the_archive() {
    let mut state = state("lock-archive");
    let _ = state.update(Message::ToggleArchiveChat(ChatId::from(CHAT_CLARA)));
    let _ = state.update(Message::SelectNavTab(NavTab::Archived));
    assert!(visible(&state, CHAT_CLARA));
    let before = state.archived_count;

    lock(&mut state, &[CHAT_CLARA]);

    assert!(!visible(&state, CHAT_CLARA));
    assert_eq!(state.archived_count, before - 1);
}

#[test]
fn a_locked_chat_counts_towards_no_unread_total_even_when_a_message_arrives() {
    let mut state = state("lock-counts");
    let _ = state.update(Message::MarkAllRead);
    let _ = state.update(Message::ToggleMarkUnread(ChatId::from(CHAT_CLARA)));
    assert_eq!(state.total_unread, 1);

    lock(&mut state, &[CHAT_CLARA]);
    send(
        &mut state,
        BackendEvent::MessageUpserted(Box::new(message(CHAT_CLARA, "new", "the secret"))),
    );

    assert_eq!(state.total_unread, 0);
    assert_eq!(state.title(), "WhatsApp");
    assert!(!listed(&state, CHAT_CLARA));
    assert_eq!(
        state.chat_lock.chats()[0].last_message_preview,
        "the secret"
    );
}

#[test]
fn a_chat_locked_while_open_is_taken_off_screen() {
    let mut state = demo_state_with("lock-open", ThemeMode::Dark, true);
    assert!(!state.messages.is_empty());

    lock(&mut state, &[CHAT_MAYA]);

    assert_eq!(state.active_chat_id, None);
    assert!(state.messages.is_empty());
    assert!(state.active_chat().is_none());
}

#[test]
fn a_voice_message_of_a_locked_chat_stops_playing() {
    let mut state = state("lock-voice");
    state.playback = Some(PlaybackState {
        message_id: Arc::from("voice"),
        chat_id: ChatId::from(CHAT_CLARA),
        from_me: false,
        path: "voice.ogg".into(),
        position_ms: 1_000,
        duration_ms: 9_000,
        speed: PlaybackSpeed::default(),
        playing: true,
    });

    lock(&mut state, &[CHAT_CLARA]);

    assert!(state.playback.is_none());
}

#[tokio::test]
async fn only_the_right_code_opens_the_locked_chats_and_leaving_locks_them_again() {
    let mut state = state("lock-folder");
    let name = title(&state, CHAT_CLARA);
    lock(&mut state, &[CHAT_CLARA]);

    click_label(&mut state, "Locked chats");
    assert!(matches!(state.chat_lock.prompt, Some(Prompt::Enter { .. })));

    enter(&mut state, "open sesame").await;
    assert!(matches!(
        state.chat_lock.prompt,
        Some(Prompt::Enter { wrong: true, .. })
    ));
    assert!(!state.chat_lock.is_unlocked());
    assert!(!shows_label(&state, &name));

    enter(&mut state, CODE).await;
    assert_eq!(state.nav_tab, NavTab::LockedChats);
    assert!(shows_label(&state, &name));

    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));
    assert_eq!(
        state.active_chat().map(|chat| chat.id.as_str()),
        Some(CHAT_CLARA)
    );
    assert!(!state.messages.is_empty());
    assert_eq!(state.nav_tab, NavTab::LockedChats);

    let _ = state.update(Message::SelectNavTab(NavTab::Chats));
    assert!(!state.chat_lock.is_unlocked());
    assert_eq!(state.active_chat_id, None);
    assert!(!shows_label(&state, &name));
}

#[tokio::test]
async fn a_page_of_chats_keeps_the_open_locked_chat_out_of_the_list() {
    let mut state = state("lock-page");
    lock(&mut state, &[CHAT_CLARA]);
    open_folder(&mut state).await;
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));

    let page = state.chats.clone();
    send(
        &mut state,
        BackendEvent::ChatsLoaded {
            chats: page,
            archived_count: 0,
            total_unread: 0,
        },
    );

    assert!(!listed(&state, CHAT_CLARA));
    assert!(state.active_chat().is_some());
}

#[tokio::test]
async fn going_to_a_locked_chat_from_elsewhere_asks_for_the_code_first() {
    let mut state = state("lock-elsewhere");
    lock(&mut state, &[CHAT_CLARA]);

    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));

    assert_eq!(state.active_chat_id, None);
    assert!(state.messages.is_empty());
    enter(&mut state, CODE).await;
    assert_eq!(state.nav_tab, NavTab::LockedChats);
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_CLARA)));
}

#[test]
fn replying_privately_to_a_locked_person_neither_opens_nor_quotes() {
    let mut state = demo_state_with("lock-reply", ThemeMode::Dark, false);
    lock(&mut state, &[CHAT_CLARA]);
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));

    let _ = state.update(Message::ReplyPrivately(QuotedMessage {
        message_id: Arc::from("quoted"),
        sender_name: Arc::from("Clara"),
        sender_color_idx: 0,
        preview: "see you".to_string(),
        media_badge: None,
        sender_jid: Some(Arc::from(CHAT_CLARA)),
        origin_chat: None,
    }));

    assert!(matches!(state.chat_lock.prompt, Some(Prompt::Enter { .. })));
    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_RUST_CORE)));
    assert_eq!(state.composer_mode, ComposerMode::Normal);
    assert!(!listed(&state, CHAT_CLARA));
}

#[test]
fn without_a_secret_code_nothing_can_be_opened() {
    let mut state = state("lock-no-code");
    snapshot(&mut state, &[CHAT_CLARA], ChatLockSettings::default());

    act(&mut state, ChatLockAction::OpenFolder);
    assert_eq!(state.chat_lock.prompt, Some(Prompt::Setup));
    act(&mut state, ChatLockAction::CodeChanged(String::new()));
    act(&mut state, ChatLockAction::Submit);

    assert!(!state.chat_lock.is_unlocked());
    assert!(shows_label(&state, "Set up your secret code"));
    let _ = state.update(Message::SelectNavTab(NavTab::LockedChats));
    assert!(!visible(&state, CHAT_CLARA));
}

#[tokio::test]
async fn a_hidden_row_appears_only_while_the_code_is_in_the_search_box() {
    let mut state = state("lock-hidden");
    snapshot(&mut state, &[CHAT_CLARA], settings(true));
    assert!(!shows_label(&state, "Locked chats"));

    search(&mut state, "opensesam").await;
    assert!(!shows_label(&state, "Locked chats"));

    search(&mut state, CODE).await;
    assert!(shows_label(&state, "Locked chats"));
    click_label(&mut state, "Locked chats");
    assert_eq!(state.nav_tab, NavTab::LockedChats);

    let _ = state.update(Message::SelectNavTab(NavTab::Chats));
    assert!(!state.chat_lock.is_unlocked());
    assert!(!shows_label(&state, "Locked chats"));
}

#[test]
fn starred_messages_statuses_and_communities_drop_a_locked_chat() {
    let mut state = state("lock-lists");
    lock(&mut state, &[CHAT_CLARA, CHAT_RUST_CORE]);
    let starred = StarredMessageItem {
        chat_id: ChatId::from(CHAT_CLARA),
        chat_title: Arc::from("Clara"),
        message: message(CHAT_CLARA, "s", "starred secret"),
    };
    let status = StatusItem {
        id: Arc::from("locked-status"),
        author_jid: Arc::from(CHAT_CLARA),
        author_name: Arc::from("Clara"),
        timestamp: 4_000_000_000,
        text_preview: "status secret".to_string(),
        bg_color_hex: 0,
        seen: false,
        avatar_color_idx: 0,
        has_media: false,
    };
    let subgroup = state.chat_lock.chats()[0].clone();
    let community = CommunitySummary {
        id: ChatId::from("120363000000000900@g.us"),
        name: Arc::from("Makers"),
        description: String::new(),
        subgroup_count: 1,
        subgroups: vec![subgroup],
        avatar_color_idx: 0,
    };

    send(
        &mut state,
        BackendEvent::StarredMessagesLoaded(vec![starred]),
    );
    send(
        &mut state,
        BackendEvent::StatusUpserted(Box::new(status.clone())),
    );
    send(&mut state, BackendEvent::StatusesLoaded(vec![status]));
    send(&mut state, BackendEvent::CommunitiesLoaded(vec![community]));

    assert!(state.starred_messages.is_empty());
    assert!(
        state
            .statuses
            .iter()
            .all(|item| item.author_jid.as_ref() != CHAT_CLARA)
    );
    assert!(state.communities[0].subgroups.is_empty());
    assert_eq!(state.communities[0].subgroup_count, 0);
}

#[test]
fn locking_removes_what_the_demo_already_listed_as_starred() {
    let mut state = state("lock-starred");
    let _ = state.update(Message::SelectNavTab(NavTab::Starred));
    let chat = state.starred_messages[0].chat_id.clone();

    lock(&mut state, &[chat.as_str()]);
    assert!(
        state
            .starred_messages
            .iter()
            .all(|item| item.chat_id != chat)
    );
    let _ = state.update(Message::SelectNavTab(NavTab::Starred));

    assert!(
        state
            .starred_messages
            .iter()
            .all(|item| item.chat_id != chat)
    );
}

#[test]
fn the_call_history_leaves_out_locked_chats() {
    let mut state = state("lock-calls");
    let name = title(&state, CHAT_CLARA);
    let _ = state.update(Message::Calls(CallsMessage::SimulateIncoming(
        ChatId::from(CHAT_CLARA),
    )));
    let _ = state.update(Message::Calls(CallsMessage::Decline));
    let _ = state.update(Message::Calls(CallsMessage::Dismiss));
    let _ = state.update(Message::SelectNavTab(NavTab::Calls));
    assert!(shows_label(&state, &name));

    lock(&mut state, &[CHAT_CLARA]);

    assert!(!shows_label(&state, &name));
    assert!(shows_label(&state, "No calls yet"));
}

#[test]
fn no_picker_offers_a_locked_chat_or_its_contact() {
    let mut state = state("lock-pickers");
    let _ = state.update(Message::SelectNavTab(NavTab::NewChat));
    state.library.contacts = vec![ContactEntry {
        jid: ChatId::from(CHAT_CLARA),
        name: title(&state, CHAT_CLARA),
        phone: "+1 555 010 0106".to_string(),
        is_saved: true,
    }];
    let clara = ChatId::from(CHAT_CLARA);

    lock(&mut state, &[CHAT_CLARA]);

    assert!(state.forward_candidates().iter().all(|c| c.id != clara));
    assert!(state.new_chat_people().iter().all(|c| c.id != clara));
    assert!(state.contact_candidates().is_empty());
    assert!(
        state
            .forward_candidates()
            .iter()
            .any(|c| c.id.as_str() == CHAT_OWEN)
    );
    state.library.dialog = Some(LibraryDialog::PickChat {
        purpose: PickPurpose::SendDocument,
        query: String::new(),
    });
    assert!(state.pickable_chats().iter().all(|c| c.id != clara));
    assert!(!state.pickable_chats().is_empty());
}

#[tokio::test]
async fn leaving_the_chats_tab_ends_what_the_searched_code_opened() {
    let mut state = state("lock-search-tab");
    snapshot(&mut state, &[CHAT_CLARA], settings(true));
    search(&mut state, CODE).await;
    assert!(state.chat_lock.is_unlocked());

    let _ = state.update(Message::SelectNavTab(NavTab::Calls));

    assert!(!state.chat_lock.is_unlocked());
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));
    assert_eq!(state.active_chat_id, None);
}

#[tokio::test]
async fn a_code_check_that_ends_after_the_window_is_put_away_opens_nothing() {
    let mut state = state("lock-search-hidden");
    snapshot(&mut state, &[CHAT_CLARA], settings(true));
    let _ = state.update(Message::SearchChatsChanged(CODE.to_string()));
    let pending = check_search(secret(), CODE.to_string()).await;

    state.lock_chats_again();
    act(&mut state, pending);

    assert!(!state.chat_lock.is_unlocked());
    assert!(state.search_query.is_empty());
}

#[tokio::test]
async fn nothing_in_the_info_of_a_locked_chat_leads_out_of_the_drawer() {
    let mut state = state("lock-info");
    lock(&mut state, &[CHAT_CLARA]);
    open_folder(&mut state).await;
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));

    let _ = state.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));

    assert!(shows_label(&state, "Mute notifications"));
    assert!(!shows_label(&state, "Starred messages"));
}

#[tokio::test]
async fn deleting_or_blocking_a_locked_chat_names_it() {
    let mut state = state("lock-confirm");
    let name = title(&state, CHAT_CLARA);
    lock(&mut state, &[CHAT_CLARA]);
    open_folder(&mut state).await;
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_CLARA)));

    state.confirm = Some(Confirmation::DeleteChat(ChatId::from(CHAT_CLARA)));
    assert!(shows_label(&state, &format!("Delete chat with {name}?")));
    state.confirm = Some(Confirmation::BlockChat(ChatId::from(CHAT_CLARA)));
    assert!(shows_label(&state, &format!("Block {name}?")));
}

#[test]
fn unlocking_on_the_phone_brings_the_chat_back() {
    let mut state = state("lock-unlock");
    lock(&mut state, &[CHAT_CLARA]);

    lock(&mut state, &[]);

    assert!(visible(&state, CHAT_CLARA));
    assert!(state.chat_lock.chats().is_empty());
}
