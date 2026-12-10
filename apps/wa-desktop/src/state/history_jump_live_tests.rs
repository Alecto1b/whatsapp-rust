//! The same navigation without the demo store: the store's answers arrive as backend events.

use super::*;
use crate::backend::BackendHandle;
use crate::backend::api::{ContactEntry, FeatureCommand, StickerItem, VoiceClip};
use crate::backend::test_support::temp_dir;
use crate::model::{BackendEvent, DemoMode, MediaQuality, ReceiptStatus, SendAs, ThemeMode};
use crate::state::Message;
use crate::state::compose::{ComposeAction, ContactPicker, EventDraft, PollDraft};
use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
use crate::state::quote_jump::{QuoteJumpAction, TimelineGeometry};
use crate::state::recording::{CaptureAction, VoiceState};
use crate::state::selection::{ForwardAction, ForwardDraft};
use crate::views::test_support::demo_state_with;
use async_channel::Receiver;
use iced::{Point, Rectangle, Size};
use std::path::PathBuf;

type Commands = Receiver<BackendCommand>;

fn maya() -> ChatId {
    ChatId::from(CHAT_MAYA)
}

fn live(label: &str) -> (AppState, Commands) {
    let mut state = demo_state_with(label, ThemeMode::Dark, true);
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir(&format!("{label}_backend")))
            .expect("backend");
    state.config.demo_mode = DemoMode::Live;
    state.demo_store = None;
    state.backend = Some(backend);
    state.has_more_local_messages = false;
    (state, commands)
}

fn drain(commands: &Commands) -> Vec<BackendCommand> {
    std::iter::from_fn(|| commands.try_recv().ok()).collect()
}

fn read_ids(commands: &Commands) -> Vec<Arc<str>> {
    drain(commands)
        .into_iter()
        .flat_map(|command| match command {
            BackendCommand::MarkChatRead { message_ids, .. } => message_ids,
            _ => Vec::new(),
        })
        .collect()
}

fn asked(commands: &Commands) -> u64 {
    drain(commands)
        .into_iter()
        .find_map(|command| match command {
            BackendCommand::History(HistoryRequest::Around { ticket, .. }) => Some(ticket),
            _ => None,
        })
        .expect("a history request")
}

fn deliver(state: &mut AppState, event: BackendEvent) {
    let _ = state.update(Message::BackendEvent(Box::new(event)));
}

fn shown(state: &AppState) -> Vec<Arc<str>> {
    state
        .messages
        .iter()
        .map(|msg| Arc::clone(&msg.id))
        .collect()
}

fn message(state: &AppState, id: &str, timestamp: i64) -> UiMessage {
    UiMessage {
        id: Arc::from(id),
        chat_id: maya(),
        timestamp,
        from_me: false,
        content: MessageContent::Text(format!("note {id}")),
        receipt: ReceiptStatus::Read,
        quoted: None,
        reactions: Vec::new(),
        ..state.messages[0].clone()
    }
}

fn own(state: &AppState, id: &str) -> UiMessage {
    UiMessage {
        from_me: true,
        receipt: ReceiptStatus::Sent,
        ..message(state, id, wacore::time::now_secs())
    }
}

fn old_stretch(state: &AppState) -> Vec<UiMessage> {
    let at = wacore::time::now_secs() - 30 * 86_400;
    vec![
        message(state, "old-1", at),
        message(state, "old-2", at + 60),
    ]
}

fn pick(state: &mut AppState, days_ago: u64) {
    let day = timefmt::wall_clock(wacore::time::now_secs()).date() - Days::new(days_ago);
    let _ = state.update(Message::HistoryJump(HistoryJumpAction::PickDay(day)));
}

fn answer(state: &mut AppState, ticket: u64, messages: Vec<UiMessage>, has_newer: bool) {
    let target = Arc::clone(&messages[0].id);
    deliver(
        state,
        BackendEvent::History(Box::new(HistoryReply::Around {
            ticket,
            chat_id: maya(),
            anchor: HistoryAnchor::Since(messages[0].timestamp),
            arrival: Arrival::Highlight,
            page: Some(HistoryPage {
                target,
                messages,
                has_older: true,
                has_newer,
            }),
        })),
    );
}

/// Opens an old stretch of Maya's chat and returns the ids of the latest one it left.
fn detach(state: &mut AppState, commands: &Commands) -> Vec<Arc<str>> {
    let latest = shown(state);
    pick(state, 30);
    let ticket = asked(commands);
    let old = old_stretch(state);
    answer(state, ticket, old, true);
    assert_eq!(shown(state), ["old-1".into(), "old-2".into()]);
    latest
}

fn latest_page(state: &mut AppState, messages: Vec<UiMessage>) {
    deliver(
        state,
        BackendEvent::MessagesLoaded {
            chat_id: maya(),
            messages,
            has_more_local: false,
            before_ts: None,
        },
    );
}

#[test]
fn every_send_from_an_old_window_goes_back_to_the_latest_messages() {
    type Send = fn(&mut AppState);
    let sends: [(&str, Send); 7] = [
        ("voice", |state| {
            state.voice = VoiceState::Encoding { chat_id: maya() };
            let clip = VoiceClip {
                path: PathBuf::from("voice.ogg"),
                duration_secs: 2,
                waveform: Vec::new(),
            };
            let _ = state.update(Message::Capture(CaptureAction::VoiceEncoded(
                maya(),
                Ok(clip),
            )));
        }),
        ("sticker", |state| {
            let attachment = crate::backend::client_bridge::local_attachment(
                std::path::Path::new("wave.webp"),
                SendAs::Detect,
                None,
            );
            state.library.stickers = vec![StickerItem {
                id: Arc::from("wave"),
                attachment,
                is_animated: false,
                is_favorite: false,
                last_used_ts: 0,
            }];
            let _ = state.update(Message::Compose(ComposeAction::SendSticker(Arc::from(
                "wave",
            ))));
        }),
        ("sticker file", |state| {
            let _ = state.update(Message::Compose(ComposeAction::StickerPicked(
                maya(),
                Some(PathBuf::from("wave.png")),
            )));
        }),
        ("poll", |state| {
            state.drafts.poll = Some(PollDraft {
                chat_id: maya(),
                question: "Lunch?".to_string(),
                options: vec!["Soup".to_string(), "Salad".to_string()],
                allow_multiple: false,
            });
            let _ = state.update(Message::Compose(ComposeAction::SubmitPoll));
        }),
        ("event", |state| {
            state.drafts.event = Some(EventDraft {
                chat_id: maya(),
                name: "Ride".to_string(),
                description: String::new(),
                location: String::new(),
                date: "2099-01-01".to_string(),
                time: "10:00".to_string(),
            });
            let _ = state.update(Message::Compose(ComposeAction::SubmitEvent));
        }),
        ("contacts", |state| {
            let jid = ChatId::from("15550100555@s.whatsapp.net");
            state.library.contacts = vec![ContactEntry {
                jid: jid.clone(),
                name: Arc::from("Ada Quill"),
                phone: "+15550100555".to_string(),
                is_saved: true,
            }];
            state.drafts.contacts = Some(ContactPicker {
                chat_id: maya(),
                selected: vec![jid],
                query: String::new(),
            });
            let _ = state.update(Message::Compose(ComposeAction::SendContacts));
        }),
        ("forward", |state| {
            state.forward = Some(ForwardDraft {
                sources: vec![state.messages[0].clone()],
                targets: vec![ChatId::from(CHAT_OWEN), maya()],
                query: String::new(),
            });
            let _ = state.update(Message::Forward(ForwardAction::Send));
        }),
    ];

    for (name, send) in sends {
        let (mut state, commands) = live("jump_sends");
        let latest = detach(&mut state, &commands);
        drain(&commands);

        send(&mut state);

        assert_eq!(shown(&state), latest, "{name}");
        let queued: Vec<bool> = drain(&commands)
            .into_iter()
            .filter_map(|command| match command {
                BackendCommand::Feature(feature) => {
                    (!matches!(*feature, FeatureCommand::SetRecording { .. })).then_some(true)
                }
                BackendCommand::LoadMessages {
                    before_ts: None, ..
                } => Some(false),
                _ => None,
            })
            .collect();
        assert_eq!(queued, [true, false], "{name}: send, then reload");

        let published = own(&state, "published");
        deliver(
            &mut state,
            BackendEvent::MessageUpserted(Box::new(published)),
        );
        assert_eq!(shown(&state).last(), Some(&"published".into()), "{name}");
    }
}

#[test]
fn forwarding_elsewhere_leaves_the_old_window_alone() {
    let (mut state, commands) = live("jump_forward_elsewhere");
    detach(&mut state, &commands);
    state.forward = Some(ForwardDraft {
        sources: vec![state.messages[0].clone()],
        targets: vec![ChatId::from(CHAT_OWEN)],
        query: String::new(),
    });

    let _ = state.update(Message::Forward(ForwardAction::Send));

    assert_eq!(shown(&state), ["old-1".into(), "old-2".into()]);
}

#[test]
fn a_text_sent_from_an_old_window_shows_its_bubble_before_the_server_answers() {
    let (mut state, commands) = live("jump_text");
    let latest = detach(&mut state, &commands);

    state.type_draft("back again");
    let _ = state.update(Message::SendComposerMessage);

    let bubble = state.messages.last().expect("bubble");
    assert_eq!(bubble.content, MessageContent::Text("back again".into()));
    assert_eq!(bubble.receipt, ReceiptStatus::Pending);
    assert_eq!(shown(&state)[..latest.len()], latest[..]);
    let order: Vec<&str> = drain(&commands)
        .iter()
        .filter_map(|command| match command {
            BackendCommand::SendText { .. } => Some("send"),
            BackendCommand::LoadMessages {
                before_ts: None, ..
            } => Some("reload"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["send", "reload"]);
}

#[test]
fn a_reload_that_beats_the_upload_to_the_store_keeps_its_bubble() {
    let (mut state, commands) = live("jump_media");
    detach(&mut state, &commands);
    let earlier = wacore::time::now_secs() - 60;
    let stored = vec![message(&state, "stored", earlier)];

    state.handle_send_attachment(
        maya(),
        PathBuf::from("trail.jpg"),
        None,
        SendAs::Detect,
        MediaQuality::Standard,
    );
    let bubble = Arc::clone(&state.messages.last().expect("bubble").id);
    latest_page(&mut state, stored.clone());

    assert_eq!(shown(&state), ["stored".into(), bubble]);
    latest_page(&mut state, stored);
    assert_eq!(shown(&state), ["stored".into()], "only that one reload");
}

#[test]
fn a_send_confirmed_while_away_is_shown_once_on_the_way_back() {
    let (mut state, commands) = live("jump_confirm");
    state.type_draft("on my way");
    let _ = state.update(Message::SendComposerMessage);
    let temp_id = Arc::clone(&state.messages.last().expect("bubble").id);
    drain(&commands);
    detach(&mut state, &commands);

    deliver(
        &mut state,
        BackendEvent::MessageSentConfirmed {
            chat_id: maya(),
            temp_id: Arc::clone(&temp_id),
            server_id: Arc::from("server-1"),
            receipt: ReceiptStatus::Sent,
        },
    );
    let _ = state.update(Message::JumpToBottom);

    assert!(!shown(&state).contains(&temp_id));
    assert_eq!(shown(&state).last(), Some(&"server-1".into()));
}

#[test]
fn a_status_reply_to_another_chat_leaves_the_open_old_window() {
    let (mut state, commands) = live("jump_status");
    detach(&mut state, &commands);
    let status = state
        .statuses
        .iter()
        .find(|status| status.author_jid.as_ref() != CHAT_MAYA)
        .cloned()
        .expect("another author");
    let _ = state.update(Message::SelectStatus(Arc::clone(&status.id)));
    let _ = state.update(Message::StatusReplyChanged("Nice one".to_string()));
    drain(&commands);

    let _ = state.update(Message::SendStatusReply);

    let queued = drain(&commands);
    assert!(
        queued
            .iter()
            .any(|command| matches!(command, BackendCommand::SendText { .. }))
    );
    assert!(!queued.iter().any(|command| matches!(
        command,
        BackendCommand::LoadMessages { chat_id, .. } if *chat_id == maya()
    )));
    assert!(state.has_newer_local_messages);
    assert_eq!(shown(&state), ["old-1".into(), "old-2".into()]);
}

#[test]
fn reselecting_the_open_chat_returns_to_its_latest_messages() {
    let (mut state, commands) = live("jump_reselect");
    let latest = detach(&mut state, &commands);

    let _ = state.update(Message::SelectChat(maya()));

    assert_eq!(shown(&state), latest);
    assert!(!state.has_newer_local_messages);
}

#[test]
fn coming_back_to_a_chat_left_on_an_old_window_shows_the_latest() {
    let (mut state, commands) = live("jump_leave_live");
    let latest = detach(&mut state, &commands);

    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
    let _ = state.update(Message::SelectChat(maya()));

    assert_eq!(shown(&state), latest);
}

#[test]
fn a_receipt_for_an_old_window_does_not_change_the_chat_list() {
    let (mut state, commands) = live("jump_receipt");
    let latest = detach(&mut state, &commands);
    let receipt_of = |state: &AppState| {
        let chat = state.chats.iter().find(|chat| chat.id == maya());
        chat.and_then(|chat| chat.last_message_receipt)
    };
    let chat = state.chats.iter_mut().find(|chat| chat.id == maya());
    let chat = chat.expect("listed");
    chat.last_message_from_me = true;
    chat.last_message_receipt = Some(ReceiptStatus::Sent);
    let receipt = |message_id: &Arc<str>| BackendEvent::MessageReceiptUpdated {
        chat_id: maya(),
        message_id: Arc::clone(message_id),
        receipt: ReceiptStatus::Read,
    };

    deliver(&mut state, receipt(&Arc::from("old-2")));
    assert_eq!(receipt_of(&state), Some(ReceiptStatus::Sent));

    deliver(&mut state, receipt(latest.last().expect("newest")));
    assert_eq!(receipt_of(&state), Some(ReceiptStatus::Read));
}

#[test]
fn a_late_older_page_is_not_put_in_front_of_a_window_that_replaced_its_own() {
    let (mut state, commands) = live("jump_late_older");
    let oldest = state.messages[0].timestamp;
    let _ = state.update(Message::LoadOlderMessages);
    detach(&mut state, &commands);
    let earlier = message(&state, "earlier", oldest - 60);

    deliver(
        &mut state,
        BackendEvent::MessagesLoaded {
            chat_id: maya(),
            messages: vec![earlier],
            has_more_local: false,
            before_ts: Some(oldest),
        },
    );

    assert_eq!(shown(&state), ["old-1".into(), "old-2".into()]);
    assert!(!state.loading_older_messages);
}

#[test]
fn a_page_asked_for_before_a_chat_was_emptied_does_not_bring_it_back() {
    type Empty = fn(&mut AppState);
    let ways: [(&str, Empty); 2] = [
        ("clear", |state| {
            let _ = state.update(Message::ClearChat(maya()));
        }),
        ("delete", |state| {
            let _ = state.update(Message::DeleteChat(maya()));
        }),
    ];

    for (name, empty) in ways {
        let (mut state, commands) = live("jump_emptied");
        pick(&mut state, 30);
        let ticket = asked(&commands);
        let old = old_stretch(&state);

        empty(&mut state);
        answer(&mut state, ticket, old, true);

        assert!(state.messages.is_empty(), "{name}");
        assert!(!state.has_newer_local_messages, "{name}");
    }
}

#[test]
fn clearing_a_chat_drops_the_jump_it_was_still_positioning() {
    let (mut state, commands) = live("jump_clear_measuring");
    detach(&mut state, &commands);
    assert!(state.quote_jump_row("old-1").is_some());

    let _ = state.update(Message::ClearChat(maya()));

    assert!(state.quote_jump_row("old-1").is_none());
}

#[test]
fn a_cleared_chat_does_not_show_its_old_messages_when_reopened() {
    let (mut state, _commands) = live("jump_clear_reopen");
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));

    let _ = state.update(Message::ClearChat(maya()));
    let _ = state.update(Message::SelectChat(maya()));

    assert!(state.messages.is_empty());
}

fn removed(message_id: &Arc<str>) -> BackendEvent {
    BackendEvent::MessageRemoved {
        chat_id: maya(),
        message_id: Arc::clone(message_id),
    }
}

#[test]
fn a_message_deleted_while_its_page_was_on_the_way_does_not_stay() {
    let (mut state, commands) = live("jump_delete_message");
    let doomed = state.messages.last().cloned().expect("newest");
    pick(&mut state, 30);
    let ticket = asked(&commands);

    let _ = state.update(Message::DeleteMessageForMe(Arc::clone(&doomed.id)));
    let kept = old_stretch(&state);
    let page = kept.into_iter().chain([doomed.clone()]).collect();
    answer(&mut state, ticket, page, false);
    deliver(&mut state, removed(&doomed.id));

    assert_eq!(shown(&state), ["old-1".into(), "old-2".into()]);
}

#[test]
fn what_left_the_store_leaves_the_kept_copy_of_a_closed_chat_too() {
    let (mut state, _commands) = live("jump_delete_kept");
    let [deleted, revoked] = [0, 1].map(|back| {
        let at = state.messages.len() - 1 - back;
        Arc::clone(&state.messages[at].id)
    });
    let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));

    deliver(&mut state, removed(&deleted));
    deliver(
        &mut state,
        BackendEvent::MessageRevoked {
            chat_id: maya(),
            message_id: Arc::clone(&revoked),
        },
    );
    let _ = state.update(Message::SelectChat(maya()));

    assert!(!shown(&state).contains(&deleted));
    let kept = state.messages.iter().find(|msg| msg.id == revoked);
    assert_eq!(kept.map(|msg| &msg.content), Some(&MessageContent::Revoked));
}

#[test]
fn a_reply_is_dropped_once_the_user_has_moved_on() {
    type MoveOn = fn(&mut AppState);
    let moves: [(&str, MoveOn); 5] = [
        ("another day", |state| pick(state, 10)),
        ("send", |state| {
            state.type_draft("never mind");
            let _ = state.update(Message::SendComposerMessage);
        }),
        ("jump to bottom", |state| {
            let _ = state.update(Message::JumpToBottom);
        }),
        ("reselect", |state| {
            let _ = state.update(Message::SelectChat(maya()));
        }),
        ("leave and return", |state| {
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
            let _ = state.update(Message::SelectChat(maya()));
        }),
    ];

    for (name, move_on) in moves {
        let (mut state, commands) = live("jump_stale");
        pick(&mut state, 30);
        let first = asked(&commands);
        move_on(&mut state);
        let before = shown(&state);

        let old = old_stretch(&state);
        answer(&mut state, first, old, true);

        assert_eq!(shown(&state), before, "{name}");
    }
}

fn geometry() -> TimelineGeometry {
    let size = |height| Size::new(800.0, height);
    TimelineGeometry {
        viewport: Rectangle::new(Point::new(0.0, 100.0), size(600.0)),
        content: Rectangle::new(Point::new(0.0, 100.0), size(3000.0)),
        from_top: 2400.0,
    }
}

fn measured(state: &mut AppState, content_y: f32) {
    let ticket = state.quote_measure_ticket_for_test().expect("measuring");
    let row = Rectangle::new(Point::new(0.0, 100.0 + content_y), Size::new(800.0, 60.0));
    let _ = state.update(Message::QuoteJump(QuoteJumpAction::Measured {
        ticket,
        row: Some(row),
        timeline: Some(geometry()),
    }));
}

fn arrives_during_a_jump(label: &str) -> (AppState, Commands, u64) {
    let (mut state, commands) = live(label);
    state.window_focused = true;
    pick(&mut state, 30);
    let ticket = asked(&commands);
    let fresh = UiMessage {
        receipt: ReceiptStatus::Delivered,
        ..message(&state, "fresh", wacore::time::now_secs())
    };
    deliver(&mut state, BackendEvent::MessageUpserted(Box::new(fresh)));
    assert_eq!(read_ids(&commands), Vec::<Arc<str>>::new(), "while loading");
    (state, commands, ticket)
}

#[test]
fn nothing_is_read_until_a_jump_has_put_the_view_somewhere() {
    for (content_y, read) in [(2900.0, vec![Arc::from("fresh")]), (300.0, Vec::new())] {
        let (mut state, commands, ticket) = arrives_during_a_jump("jump_reads");
        let page = state.messages.clone();
        answer(&mut state, ticket, page, false);
        let _ = state.update(Message::TimelineScrolled(0.0));
        assert_eq!(
            read_ids(&commands),
            Vec::<Arc<str>>::new(),
            "while measuring"
        );

        measured(&mut state, content_y);

        assert_eq!(read_ids(&commands), read, "row at {content_y}");
    }
}

#[test]
fn a_jump_overtaken_by_a_send_does_not_hold_reads_back() {
    let (mut state, commands, _) = arrives_during_a_jump("jump_overtaken");

    state.type_draft("never mind");
    let _ = state.update(Message::SendComposerMessage);

    assert_eq!(read_ids(&commands), [Arc::from("fresh")]);
}

#[test]
fn a_jump_the_store_could_not_answer_does_not_hold_reads_back() {
    let (mut state, commands, ticket) = arrives_during_a_jump("jump_failed");

    deliver(
        &mut state,
        BackendEvent::History(Box::new(HistoryReply::Failed { ticket })),
    );

    assert_eq!(read_ids(&commands), [Arc::from("fresh")]);
}
