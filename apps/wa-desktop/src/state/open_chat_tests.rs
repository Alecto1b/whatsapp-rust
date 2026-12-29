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

#[test]
fn a_private_reply_body_stays_with_its_owner_even_after_resuming_as_text() {
    use crate::model::{AuthState, BackendEvent};

    const PRIVATE: &str = "Only for my original account";
    const PLAIN: &str = "An unrelated, ordinary draft";
    for reopen in [false, true] {
        let mut state = replying_privately("private-reply-body-owner");
        let direct = state.active_chat_id.clone().expect("private reply DM");
        let plain = ChatId::from(CHAT_MAYA);
        assert_ne!(direct, plain);
        let owner = state.auth.clone();
        let auth = |state| Message::BackendEvent(Box::new(BackendEvent::AuthChanged(state)));

        state.type_draft(PRIVATE);
        let _ = state.update(Message::SelectChat(plain.clone()));
        assert_eq!(state.draft_of(&direct), Some(PRIVATE));
        state.type_draft(PLAIN);
        let _ = state.update(Message::SelectChat(direct.clone()));
        assert_eq!(state.composer.text(), PRIVATE);
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        if !reopen {
            let _ = state.update(Message::CloseActiveChat);
        }

        let dir = temp_dir("private-reply-body-fake-channel");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fixture");
        state.backend = Some(backend);
        state.demo_store = None;
        let _ = state.update(auth(AuthState::Disconnected {
            reason: "temporary fixture disconnect".into(),
        }));
        let _ = state.update(auth(owner));
        if reopen {
            assert_eq!(state.composer.text(), PRIVATE);
        } else {
            assert_eq!(state.draft_of(&direct), Some(PRIVATE));
        }

        let _ = state.update(auth(AuthState::Connected {
            self_jid: Arc::from("fictional-other-owner@example.test"),
            self_name: String::new(),
            self_about: String::new(),
        }));
        assert_eq!(state.draft_of(&direct), None);
        assert_eq!(state.draft_of(&plain), Some(PLAIN));
        let _ = state.update(Message::SelectChat(direct));
        assert!(state.composer.is_empty());
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        let _ = state.update(Message::SendComposerMessage);
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|c| matches!(c, BackendCommand::SendText { .. }))
        );
    }
}

#[test]
fn logout_clears_active_and_already_parked_reply_bodies_before_backend_ack() {
    for private_reply in [false, true] {
        for parked in [false, true] {
            let mut state = if private_reply {
                replying_privately("logout-private-reply-body")
            } else {
                let mut state =
                    demo_state_with("logout-ordinary-reply-body", ThemeMode::Dark, true);
                let _ = state.update(Message::SelectChat(ChatId::from(CHAT_RUST_CORE)));
                let quote = quote_of(&group_message(&state));
                let _ = state.update(Message::StartReply(quote));
                state
            };
            let chat = state.active_chat_id.clone().expect("reply destination");
            state.type_draft("Delete the old reply draft on logout");
            if parked {
                let _ = state.update(Message::CloseActiveChat);
                assert!(state.draft_of(&chat).is_some());
            }
            let dir = temp_dir("quote-logout-fake-channel");
            let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fixture");
            state.backend = Some(backend);
            state.demo_store = None;

            let _ = state.update(Message::Logout);
            assert!(state.active_chat_id.is_none());
            assert!(state.composer.is_empty());
            assert_eq!(state.composer_mode, ComposerMode::Normal);
            assert_eq!(state.draft_of(&chat), None);
            let outgoing: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
            assert_eq!(
                outgoing
                    .iter()
                    .filter(|c| matches!(c, BackendCommand::Logout))
                    .count(),
                1
            );
            assert!(
                !outgoing
                    .iter()
                    .any(|c| matches!(c, BackendCommand::SendText { .. }))
            );
        }
    }
}

#[test]
fn restarting_never_loads_unsent_private_origin_body_from_drafts_json() {
    use crate::model::DemoMode;
    use crate::state::drafts::ChatDrafts;

    const PRIVATE_BODY: &str = "Fictional private group reply body";
    const PLAIN_BODY: &str = "Fictional ordinary text draft";
    let plain = ChatId::from(CHAT_MAYA);
    let mut persisted_private_bodies = Vec::new();
    for cancel in [
        None,
        Some(Message::CancelComposerMode),
        Some(Message::EscapePressed),
    ] {
        let mut state = demo_state_with("private-draft-restart", ThemeMode::Dark, true);
        let _ = state.update(Message::SelectChat(plain.clone()));
        state.type_draft(PLAIN_BODY);
        let quote = quote_of(&group_message(&state));
        let _ = state.update(Message::ReplyPrivately(quote));
        let direct = state.active_chat_id.clone().expect("fictional private DM");
        assert_ne!(direct, plain);
        state.type_draft(PRIVATE_BODY);
        if let Some(action) = cancel {
            let _ = state.update(action);
            assert_eq!(state.composer_mode, ComposerMode::Normal);
            assert_eq!(state.composer.text(), PRIVATE_BODY);
        }
        let _ = state.update(Message::SelectChat(plain.clone()));
        assert_eq!(state.draft_of(&direct), Some(PRIVATE_BODY));
        assert_eq!(state.composer.text(), PLAIN_BODY);

        // Switch only the fixture's save switch: no real login or application boot.
        let dir = temp_dir("private-draft-restart-file");
        state.config.data_dir = dir.clone();
        state.config.demo_mode = DemoMode::Live;
        state.drafts_dirty = true;
        state.save_drafts_now();
        let reloaded = ChatDrafts::load(&dir);
        assert_eq!(reloaded.get(&plain), Some(PLAIN_BODY));
        persisted_private_bodies.push(reloaded.get(&direct).is_some());
    }
    assert_eq!(
        persisted_private_bodies,
        [false, false, false],
        "private-origin body persisted: [untouched, cancel, escape]"
    );
}

#[test]
fn explicitly_clearing_cancelled_private_body_can_store_new_plain_text() {
    use crate::model::DemoMode;
    use crate::state::drafts::ChatDrafts;

    use iced::widget::text_editor::{Action, Edit};

    let mut state = replying_privately("private-draft-explicit-clear");
    let direct = state.active_chat_id.clone().expect("fictional private DM");
    state.type_draft("Fictional former body");
    let _ = state.update(Message::CancelComposerMode);
    assert_eq!(state.composer_mode, ComposerMode::Normal);
    let _ = state.update(Message::ComposerAction(Action::SelectAll));
    let _ = state.update(Message::ComposerAction(Action::Edit(Edit::Backspace)));
    assert!(state.composer.is_empty());
    state.type_draft("Genuinely new ordinary text");
    let _ = state.update(Message::CloseActiveChat);

    let dir = temp_dir("private-replacement-restart-file");
    state.config.data_dir = dir.clone();
    state.config.demo_mode = DemoMode::Live;
    state.drafts_dirty = true;
    state.save_drafts_now();
    assert_eq!(
        ChatDrafts::load(&dir).get(&direct),
        Some("Genuinely new ordinary text")
    );
}

#[test]
fn a_small_edit_after_private_quote_cancel_is_not_a_new_plain_draft() {
    use crate::model::DemoMode;
    use crate::state::drafts::ChatDrafts;
    use iced::widget::text_editor::{Action, Edit, Motion};

    let mut state = replying_privately("private-draft-partial-edit");
    let direct = state.active_chat_id.clone().expect("fictional private DM");
    state.type_draft("Fictional private draft");
    let _ = state.update(Message::CancelComposerMode);
    let _ = state.update(Message::ComposerAction(Action::Move(Motion::DocumentEnd)));
    let _ = state.update(Message::ComposerAction(Action::Edit(Edit::Insert('!'))));
    assert_eq!(state.composer.text(), "Fictional private draft!");
    let _ = state.update(Message::CloseActiveChat);

    let dir = temp_dir("private-partial-edit-restart-file");
    state.config.data_dir = dir.clone();
    state.config.demo_mode = DemoMode::Live;
    state.drafts_dirty = true;
    state.save_drafts_now();
    assert_eq!(ChatDrafts::load(&dir).get(&direct), None);
}

#[test]
fn entering_a_private_reply_with_unchanged_saved_text_rewrites_the_snapshot() {
    use crate::model::DemoMode;
    use crate::state::drafts::ChatDrafts;

    const BODY: &str = "Initially an ordinary saved body";
    let mut state = demo_state_with("private-origin-unchanged", ThemeMode::Dark, true);
    let quote = quote_of(&group_message(&state));
    let direct = ChatId::from(AUTHOR);
    let _ = state.update(Message::SelectChat(direct.clone()));
    state.type_draft(BODY);
    let dir = temp_dir("private-origin-unchanged-file");
    state.config.data_dir = dir.clone();
    state.config.demo_mode = DemoMode::Live;
    state.save_drafts_now();
    assert_eq!(ChatDrafts::load(&dir).get(&direct), Some(BODY));
    assert!(!state.drafts_dirty);

    // The inner application entry point leaves its returned async task unrun:
    // write the changed snapshot synchronously, without altering the text.
    let _ = state.reply_privately(quote);
    assert_eq!(state.active_chat_id.as_ref(), Some(&direct));
    assert_eq!(state.composer.text(), BODY);
    assert!(state.drafts_dirty);
    state.save_drafts_now();
    assert_eq!(ChatDrafts::load(&dir).get(&direct), None);
}

#[test]
fn same_buffer_full_replacement_keeps_private_origin_until_explicit_clear() {
    use crate::model::DemoMode;
    use crate::state::drafts::ChatDrafts;

    for replacement in [
        "Fictional private body, with a new suffix",
        "FictIonal private body",
        "Fictional PRIVATE body",
        "A wholly different select-all overwrite",
    ] {
        let mut state = replying_privately("private-origin-repaste");
        let direct = state.active_chat_id.clone().expect("fictional private DM");
        state.type_draft("Fictional private body");
        let _ = state.update(Message::CancelComposerMode);
        state.type_draft(replacement);
        assert_eq!(state.composer.text(), replacement);
        let _ = state.update(Message::CloseActiveChat);
        let dir = temp_dir("private-origin-repaste-file");
        state.config.data_dir = dir.clone();
        state.config.demo_mode = DemoMode::Live;
        state.drafts_dirty = true;
        state.save_drafts_now();
        assert_eq!(ChatDrafts::load(&dir).get(&direct), None);
    }
}

#[test]
fn cached_chat_cannot_start_a_private_reply_before_the_first_owner_connects() {
    use crate::model::{AuthState, BackendEvent, DemoMode};

    const ORDINARY: &str = "Ordinary fictional group draft";
    for pending in [
        AuthState::Connecting,
        AuthState::Disconnected {
            reason: "Fictional cold start".into(),
        },
        AuthState::Connected {
            self_jid: Arc::from("me"),
            self_name: String::new(),
            self_about: String::new(),
        },
    ] {
        let mut state = demo_state_with("private-reply-before-owner", ThemeMode::Dark, true);
        let group = ChatId::from(CHAT_RUST_CORE);
        let _ = state.update(Message::SelectChat(group.clone()));
        let quote = quote_of(&group_message(&state));
        state.clear_reply_drafts();
        state.config.demo_mode = DemoMode::Live;
        state.auth = AuthState::Initializing;
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            pending,
        ))));
        state.type_draft(ORDINARY);

        let _ = state.update(Message::ReplyPrivately(quote.clone()));
        assert_eq!(state.active_chat_id.as_ref(), Some(&group));
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        assert_eq!(state.composer.text(), ORDINARY);
        assert!(
            state
                .toast_error
                .as_deref()
                .is_some_and(|notice| notice.contains("connect before replying privately"))
        );

        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            AuthState::Connected {
                self_jid: Arc::from("fictional-owner@example.test"),
                self_name: "Fixture".into(),
                self_about: String::new(),
            },
        ))));
        // An auth event never adopts or opens the previously rejected private reply.
        assert_eq!(state.active_chat_id.as_ref(), Some(&group));
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        let _ = state.update(Message::ReplyPrivately(quote.clone()));
        assert_eq!(state.active_chat_id, Some(ChatId::from(AUTHOR)));
        assert!(state.composer.is_empty());
        assert_eq!(state.draft_of(&group), Some(ORDINARY));
        assert_eq!(state.composer_mode, ComposerMode::ReplyingTo(quote));
    }
}

#[test]
fn bounded_pages_restore_ordinary_quote_unless_the_owning_page_matches_a_revoked_row() {
    use crate::model::{BackendEvent, MessageContent};

    const TARGET: &str = "rc-old-01";
    const BODY: &str = "Fictional reply to the older page";
    let group = ChatId::from(CHAT_RUST_CORE);
    let other = ChatId::from(CHAT_MAYA);

    for owning_page_revoked in [false, true] {
        let mut state = demo_state_with("ordinary-quote-cold-page", ThemeMode::Dark, true);
        let _ = state.update(Message::SelectChat(group.clone()));
        let recent_page = state.messages.clone();
        assert!(!recent_page.is_empty());
        assert!(recent_page.iter().all(|row| row.id.as_ref() != TARGET));
        let _ = state.update(Message::LoadOlderMessages);
        let old = state
            .messages
            .iter()
            .find(|row| row.id.as_ref() == TARGET)
            .expect("older synthetic group row")
            .clone();
        let quote = quote_of(&old);
        let _ = state.update(Message::StartReply(quote.clone()));
        state.type_draft(BODY);

        // No real backend, account, or network: just supply pages and inspect commands.
        let dir = temp_dir("ordinary-quote-cold-page-commands");
        let (backend, commands) = BackendHandle::with_command_receiver(&dir).expect("fixture");
        state.backend = Some(backend);
        state.demo_store = None;
        let loaded = |chat_id, messages| {
            Message::BackendEvent(Box::new(BackendEvent::MessagesLoaded {
                chat_id,
                messages,
                has_more_local: true,
                prepend: false,
            }))
        };

        let _ = state.update(Message::SelectChat(other.clone()));
        assert!(state.composer.is_empty());
        let foreign = UiMessage {
            chat_id: other.clone(),
            content: MessageContent::Revoked,
            ..old.clone()
        };
        let _ = state.update(loaded(other.clone(), vec![foreign]));
        assert!(state.messages.iter().any(|row| {
            row.chat_id == other
                && row.id.as_ref() == TARGET
                && matches!(row.content, MessageContent::Revoked)
        }));

        // An owning-chat page may merely omit the old target, or carry positive
        // revocation evidence while the draft is parked. Don't depend on a warm hit.
        let mut parked_page = recent_page.clone();
        if owning_page_revoked {
            parked_page.push(UiMessage {
                content: MessageContent::Revoked,
                ..old
            });
        }
        let _ = state.update(loaded(group.clone(), parked_page));
        state.warm.remove(&group);
        let _ = state.update(Message::SelectChat(group.clone()));
        assert!(state.messages.is_empty());
        let _ = state.update(loaded(group.clone(), recent_page));
        assert!(state.has_more_local_messages);
        assert!(state.messages.iter().all(|row| row.id.as_ref() != TARGET));
        assert_eq!(state.composer.text(), BODY);
        assert!(
            !std::iter::from_fn(|| commands.try_recv().ok())
                .any(|cmd| matches!(cmd, BackendCommand::SendText { .. }))
        );

        let expected = if owning_page_revoked {
            ComposerMode::ReplyUnavailable
        } else {
            ComposerMode::ReplyingTo(quote)
        };
        assert_eq!(state.composer_mode, expected);
    }
}
