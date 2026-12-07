use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, ChatId, ComposerMode, QuotedMessage, ThemeMode, UiMessage};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_RUST_CORE};
use crate::state::{AppState, Message};
use crate::views::test_support::{demo_state_with, send_text};
use std::sync::Arc;

const AUTHOR: &str = "15550100777@s.whatsapp.net";

fn group_message(state: &AppState) -> UiMessage {
    let template = state.messages[0].clone();
    UiMessage {
        id: Arc::from("group-msg-1"),
        chat_id: ChatId::from(CHAT_RUST_CORE),
        sender_jid: Arc::from(AUTHOR),
        sender_name: Arc::from("Robin Hale"),
        from_me: false,
        ..template
    }
}

fn quote_of(message: &UiMessage) -> QuotedMessage {
    QuotedMessage {
        message_id: Arc::clone(&message.id),
        sender_name: Arc::clone(&message.sender_name),
        sender_color_idx: 0,
        preview: "Lunch at noon?".to_string(),
        media_badge: None,
        sender_jid: Some(Arc::clone(&message.sender_jid)),
        origin_chat: Some(message.chat_id.clone()),
    }
}

fn replying_privately(label: &str) -> AppState {
    let mut state = demo_state_with(label, ThemeMode::Dark, true);
    let quote = quote_of(&group_message(&state));
    let _ = state.update(Message::ReplyPrivately(quote));
    state
}

#[test]
fn replying_privately_opens_the_authors_chat_with_the_group_message_quoted() {
    let state = replying_privately("private-reply-open");

    assert_eq!(state.active_chat_id, Some(ChatId::from(AUTHOR)));
    assert_eq!(
        state.active_chat().map(|chat| chat.title.as_ref()),
        Some("Robin Hale")
    );
    assert!(matches!(
        &state.composer_mode,
        ComposerMode::ReplyingTo(quote)
            if quote.origin_chat == Some(ChatId::from(CHAT_RUST_CORE))
    ));
    assert!(!state.chats.iter().any(|chat| chat.id.as_str() == AUTHOR));
}

#[test]
fn a_private_reply_is_sent_to_the_author_and_lists_the_new_chat() {
    let mut state = replying_privately("private-reply-send");
    let dir = temp_dir("private-reply-send-backend");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
    state.backend = Some(backend);
    state.demo_store = None;

    send_text(&mut state, "Just between us");

    let sent = std::iter::from_fn(|| commands.try_recv().ok()).find_map(|command| match command {
        BackendCommand::SendText {
            chat_id, reply_to, ..
        } => Some((chat_id, reply_to)),
        _ => None,
    });
    let (chat_id, reply_to) = sent.expect("text sent");
    assert_eq!(chat_id.as_str(), AUTHOR);
    let quote = reply_to.expect("quote kept");
    assert_eq!(quote.sender_jid.as_deref(), Some(AUTHOR));
    assert_eq!(quote.origin_chat, Some(ChatId::from(CHAT_RUST_CORE)));
    assert!(state.chats.iter().any(|chat| chat.id.as_str() == AUTHOR));
}

#[test]
fn leaving_a_new_chat_without_writing_keeps_it_out_of_the_list() {
    let mut state = replying_privately("private-reply-leave");
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));

    assert!(!state.chats.iter().any(|chat| chat.id.as_str() == AUTHOR));
    assert_eq!(
        state.active_chat().map(|chat| chat.id.clone()),
        Some(ChatId::from(CHAT_MAYA))
    );
}

#[test]
fn replying_privately_to_someone_with_a_chat_reopens_that_chat() {
    let mut state = demo_state_with("private-reply-known", ThemeMode::Dark, true);
    let mut message = group_message(&state);
    message.sender_jid = Arc::from(CHAT_MAYA);
    let chats_before = state.chats.len();

    let _ = state.update(Message::ReplyPrivately(quote_of(&message)));

    assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));
    assert_eq!(state.chats.len(), chats_before);
}
