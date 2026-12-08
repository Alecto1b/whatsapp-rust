use crate::backend::BackendHandle;
use crate::backend::api::FeatureEvent;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, BackendEvent, ChatId, QuotedMessage, ThemeMode};
use crate::state::demo_seed::CHAT_RUST_CORE;
use crate::state::open_chat::unlisted_chat;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use std::sync::Arc;

const NUMBER: &str = "15550100777@s.whatsapp.net";
const HIDDEN: &str = "100000000000777@lid";

fn with_chat_under(label: &str, chat: &str, other_address: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, false);
    state
        .chats
        .push(unlisted_chat(ChatId::from(chat), Arc::from("Robin Hale")));
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
        Box::new(FeatureEvent::PersonChatsLoaded(vec![(
            Arc::from(other_address),
            ChatId::from(chat),
        )])),
    ))));
    state
}

fn quote_from(author: &str) -> QuotedMessage {
    QuotedMessage {
        message_id: Arc::from("group-msg-1"),
        sender_name: Arc::from("Robin Hale"),
        sender_color_idx: 0,
        preview: "Lunch at noon?".to_string(),
        media_badge: None,
        sender_jid: Some(Arc::from(author)),
        origin_chat: Some(ChatId::from(CHAT_RUST_CORE)),
    }
}

fn chat_count(state: &AppState, id: &str) -> usize {
    state
        .chats
        .iter()
        .filter(|chat| chat.id.as_str() == id)
        .count()
}

#[test]
fn a_private_reply_to_a_number_opens_the_chat_kept_under_the_hidden_id() {
    let mut state = with_chat_under("person-hidden", HIDDEN, NUMBER);

    let _ = state.update(Message::ReplyPrivately(quote_from(NUMBER)));

    assert_eq!(state.active_chat_id, Some(ChatId::from(HIDDEN)));
    assert!(state.unlisted_chat.is_none());
    assert_eq!(chat_count(&state, NUMBER), 0);
}

#[test]
fn a_private_reply_to_a_hidden_id_opens_the_chat_kept_under_the_number() {
    let mut state = with_chat_under("person-number", NUMBER, HIDDEN);

    let _ = state.update(Message::ReplyPrivately(quote_from(HIDDEN)));

    assert_eq!(state.active_chat_id, Some(ChatId::from(NUMBER)));
    assert!(state.unlisted_chat.is_none());
}

#[test]
fn a_private_reply_uses_the_number_chat_even_when_both_addresses_are_loaded() {
    let mut state = with_chat_under("person-both", NUMBER, HIDDEN);
    state
        .chats
        .push(unlisted_chat(ChatId::from(HIDDEN), Arc::from("Robin Hale")));

    let _ = state.update(Message::ReplyPrivately(quote_from(HIDDEN)));

    assert_eq!(state.active_chat_id, Some(ChatId::from(NUMBER)));
    assert!(state.unlisted_chat.is_none());
}

#[test]
fn a_chat_not_loaded_into_the_list_still_opens_under_the_address_it_is_kept_under() {
    let mut state = demo_state_with("person-unloaded", ThemeMode::Dark, false);
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
        Box::new(FeatureEvent::PersonChatsLoaded(vec![(
            Arc::from(NUMBER),
            ChatId::from(HIDDEN),
        )])),
    ))));

    let _ = state.update(Message::StartChat(
        ChatId::from(NUMBER),
        Arc::from("Robin Hale"),
    ));

    assert_eq!(state.active_chat_id, Some(ChatId::from(HIDDEN)));
}

#[test]
fn a_status_reply_to_a_hidden_id_goes_to_the_chat_kept_under_the_number() {
    let mut state = with_chat_under("person-status", NUMBER, HIDDEN);
    let status_id = {
        let status = state.statuses.first_mut().expect("demo status");
        status.author_jid = Arc::from(HIDDEN);
        Arc::clone(&status.id)
    };
    let dir = temp_dir("person-status-backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;

    let _ = state.update(Message::SelectStatus(status_id));
    let _ = state.update(Message::StatusReplyChanged("Nice one".to_string()));
    let _ = state.update(Message::SendStatusReply);

    let sent_to = std::iter::from_fn(|| commands.try_recv().ok())
        .find_map(|command| match command {
            BackendCommand::SendText { chat_id, .. } => Some(chat_id),
            _ => None,
        })
        .expect("reply sent");
    assert_eq!(sent_to, ChatId::from(NUMBER));
}

#[test]
fn logging_out_forgets_who_has_which_chat() {
    let mut state = with_chat_under("person-logout", HIDDEN, NUMBER);

    state.forget_account();

    assert_eq!(
        state.chat_of_person(ChatId::from(NUMBER)),
        ChatId::from(NUMBER)
    );
}
