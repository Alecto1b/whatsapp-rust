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

#[test]
fn an_ordinary_reply_switch_emits_no_send_until_the_explicit_action() {
    const BODY: &str = "Only on explicit send";
    let group = ChatId::from(CHAT_RUST_CORE);
    let direct = ChatId::from(CHAT_MAYA);

    for cancel in [false, true] {
        let mut state = demo_state_with("ordinary-quoted-command", ThemeMode::Dark, true);
        let _ = state.update(Message::SelectChat(group.clone()));
        let _ = state.update(Message::LoadOlderMessages);
        let source = state
            .messages
            .iter()
            .find(|row| row.id.as_ref() == "rc-old-01")
            .expect("older group fixture");
        let quote = quote_of(source);
        let _ = state.update(Message::StartReply(quote.clone()));
        state.type_draft(BODY);

        let dir = temp_dir("ordinary-quoted-command-backend");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("backend");
        state.backend = Some(backend);
        state.demo_store = None;
        let sends = || {
            std::iter::from_fn(|| commands.try_recv().ok())
                .filter_map(|command| match command {
                    BackendCommand::SendText {
                        chat_id,
                        text,
                        reply_to,
                        ..
                    } => Some((chat_id, text, reply_to)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        if cancel {
            let _ = state.update(Message::CancelComposerMode);
        }
        let _ = state.update(Message::SelectChat(direct.clone()));
        assert!(state.composer.is_empty());
        let _ = state.update(Message::SelectChat(group.clone()));
        assert_eq!(state.composer.text(), BODY);
        assert!(sends().is_empty());
        let _ = state.update(Message::SendComposerMessage);
        let _ = state.update(Message::SendComposerMessage);
        assert_eq!(
            sends(),
            vec![(group.clone(), BODY.to_string(), (!cancel).then_some(quote))]
        );
    }
}

#[test]
fn edited_or_reclassified_quote_uses_only_the_last_known_safe_preview() {
    use crate::backend::api::FeatureEvent;
    use crate::model::{BackendEvent, MessageContent, Withheld};
    use crate::state::edit_draft::EditAction;

    let group = ChatId::from(CHAT_RUST_CORE);
    let other = ChatId::from(CHAT_MAYA);
    for (parked, unavailable) in [
        (false, MessageContent::Revoked),
        (true, MessageContent::Withheld(Withheld::ViewOnce)),
    ] {
        let mut state = demo_state_with("ordinary-updated-source", ThemeMode::Dark, true);
        let _ = state.update(Message::SelectChat(group.clone()));
        let own = send_text(&mut state, "Original demo message");
        let source = state
            .messages
            .iter()
            .find(|row| row.id == own)
            .expect("own fixture");
        let quote = quote_of(source);
        let id = Arc::clone(&quote.message_id);
        let _ = state.update(Message::StartReply(quote.clone()));
        state.type_draft("One explicit send");
        let dir = temp_dir("ordinary-updated-channel");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fixture");
        state.backend = Some(backend);
        state.demo_store = None;

        let observe = |event| Message::BackendEvent(Box::new(event));
        let content = |body| {
            observe(BackendEvent::Feature(Box::new(
                FeatureEvent::MessageContentChanged {
                    chat_id: group.clone(),
                    message_id: Arc::clone(&id),
                    content: body,
                },
            )))
        };
        let park = |state: &mut AppState| {
            if parked {
                let _ = state.update(Message::SelectChat(other.clone()));
            }
        };
        let resume = |state: &mut AppState| {
            if parked {
                let _ = state.update(Message::SelectChat(group.clone()));
            }
        };
        let expect_preview = |state: &AppState, preview: &str| {
            assert_eq!(
                state.composer_mode,
                ComposerMode::ReplyingTo(QuotedMessage {
                    preview: preview.into(),
                    ..quote.clone()
                })
            );
        };
        let _ = state.update(Message::Edit(EditAction::Open(Arc::clone(&id))));
        state.type_edit("local revision");
        let _ = state.update(Message::Edit(EditAction::Save));
        expect_preview(&state, "local revision");
        park(&mut state);
        let _ = state.update(observe(BackendEvent::MessageEdited {
            chat_id: group.clone(),
            message_id: Arc::clone(&id),
            new_text: "remote\nedit".into(),
        }));
        resume(&mut state);
        expect_preview(&state, "remote edit");
        park(&mut state);
        let _ = state.update(content(MessageContent::Text("canonical revision".into())));
        resume(&mut state);
        expect_preview(&state, "canonical revision");

        park(&mut state);
        let _ = state.update(content(unavailable));
        let _ = state.update(observe(BackendEvent::MessageEdited {
            chat_id: group.clone(),
            message_id: Arc::clone(&id),
            new_text: "late backend edit".into(),
        }));
        resume(&mut state);
        assert_eq!(state.composer_mode, ComposerMode::ReplyUnavailable);

        park(&mut state);
        let _ = state.update(content(MessageContent::Text("late revision".into())));
        resume(&mut state);
        assert_eq!(state.composer_mode, ComposerMode::ReplyUnavailable);
        let _ = state.update(Message::SendComposerMessage);
        assert_eq!(state.composer.text(), "One explicit send");
        let sends = || {
            std::iter::from_fn(|| commands.try_recv().ok())
                .filter_map(|c| match c {
                    BackendCommand::SendText {
                        chat_id,
                        text,
                        reply_to,
                        ..
                    } => Some((chat_id, text, reply_to)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(sends().is_empty());
        let _ = state.update(Message::CancelComposerMode);
        assert!(sends().is_empty());
        let _ = state.update(Message::SendComposerMessage);
        assert_eq!(sends(), [(group.clone(), "One explicit send".into(), None)]);
    }
}

#[test]
fn replacing_the_session_discards_an_active_private_group_reply() {
    use crate::model::{AuthState, BackendEvent};

    let mut state = replying_privately("private-reply-old-owner");
    state.type_draft("Old account only");
    let dir = temp_dir("private-reply-account-channel");
    let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fixture");
    state.backend = Some(backend);
    state.demo_store = None;
    let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        AuthState::Connected {
            self_jid: Arc::from("different@example.test"),
            self_name: String::new(),
            self_about: String::new(),
        },
    ))));
    assert!(state.composer.is_empty());
    assert_eq!(state.composer_mode, ComposerMode::Normal);
    let _ = state.update(Message::SendComposerMessage);
    assert!(
        !std::iter::from_fn(|| commands.try_recv().ok())
            .any(|c| matches!(c, BackendCommand::SendText { .. }))
    );
}
