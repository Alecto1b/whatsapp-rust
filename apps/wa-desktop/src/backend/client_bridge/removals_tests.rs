//! A window and a bridge over one store, exchanging real commands and events.

use super::super::local_attachment;
use super::super::media_job::MediaSendJob;
use super::super::media_job_tests::{GatedUploader, deps};
use super::super::session_end::tests::{Account, linked_account, run};
use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{
    BackendCommand, BackendEvent, ChatId, MessageContent, NavTab, ReceiptStatus, SendAs, ThemeMode,
    UiMessage,
};
use crate::state::attach_preview::{PreviewAction, read_items};
use crate::state::chats::ChatsAction;
use crate::state::history_jump::HistoryJumpAction;
use crate::state::read_receipts::JumpBadge;
use crate::state::selection::SelectionAction;
use crate::state::unread_divider::UnreadDivider;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use async_channel::Receiver;
use std::path::Path;
use std::sync::Arc;
use wacore::types::events::{ClearChatUpdate, DeleteChatUpdate, DeleteMessageForMeUpdate, Event};
use wacore_binary::Jid;
use waproto::whatsapp as wa;

const CHAT: &str = "15550100001@s.whatsapp.net";
const HIDDEN: &str = "100000000000001@lid";
const PLAIN: &str = "m-1";
const STARRED: &str = "m-2";
/// Covers both messages every desk opens on.
const THROUGH: i64 = 1_800_000_001;
const LATER: i64 = 1_800_000_100;

struct Desk {
    account: Account,
    state: AppState,
    commands: Receiver<BackendCommand>,
    chat: ChatId,
}

fn jid(address: &str) -> Jid {
    address.parse().expect("jid")
}

impl Desk {
    /// The chat open on a plain and a starred message.
    fn open(label: &str) -> Self {
        Self::open_at(label, CHAT)
    }

    fn open_at(label: &str, address: &str) -> Self {
        let account = linked_account(label);
        let first = account
            .ctx
            .store
            .query_messages(&ChatId::from(CHAT), None, 1)
            .expect("messages")
            .0
            .remove(0);
        let chat = ChatId::from(address);
        let plain = UiMessage {
            chat_id: chat.clone(),
            ..first
        };
        let starred = UiMessage {
            id: Arc::from(STARRED),
            timestamp: THROUGH,
            content: MessageContent::Text("hi again".to_string()),
            is_starred: true,
            ..plain.clone()
        };
        for message in [&plain, &starred] {
            account
                .ctx
                .store
                .upsert_message(message, false)
                .expect("message");
        }
        let mut state = demo_state_with(label, ThemeMode::Dark, false);
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(&format!("{label}_window")))
                .expect("backend");
        state.go_live(backend);
        let mut desk = Self {
            account,
            state,
            commands,
            chat,
        };
        let _ = desk.state.update(Message::SelectChat(desk.chat.clone()));
        desk.settle();
        assert_eq!(desk.shown(), [PLAIN, STARRED]);
        desk
    }

    fn message(&self, id: &str, timestamp: i64) -> UiMessage {
        UiMessage {
            id: Arc::from(id),
            timestamp,
            content: MessageContent::Text(format!("hi {id}")),
            is_starred: false,
            ..self.state.messages[0].clone()
        }
    }

    fn pending(&self, id: &str) -> UiMessage {
        UiMessage {
            from_me: true,
            receipt: ReceiptStatus::Pending,
            ..self.message(id, THROUGH)
        }
    }

    fn file(&self, id: &str, name: &str, send_as: SendAs) -> UiMessage {
        UiMessage {
            content: MessageContent::Media {
                attachment: Box::new(local_attachment(Path::new(name), send_as, None)),
                caption: None,
            },
            ..self.message(id, THROUGH)
        }
    }

    /// Puts a message on screen that the store has not written.
    fn show(&mut self, message: UiMessage) {
        let _ = self.state.update(Message::BackendEvent(Box::new(
            BackendEvent::MessageUpserted(Box::new(message)),
        )));
    }

    fn arrive(&mut self, message: UiMessage) {
        self.account
            .ctx
            .store
            .upsert_message(&message, !message.from_me)
            .expect("message");
        self.show(message);
    }

    /// Lets the bridge work through what the window asked for, leaving its answers in flight.
    fn serve(&mut self) {
        while let Ok(command) = self.commands.try_recv() {
            run(self.account.ctx.handle_command(command));
        }
    }

    fn deliver(&mut self) {
        for event in self.account.drain() {
            let _ = self.state.update(Message::BackendEvent(Box::new(event)));
        }
    }

    fn settle(&mut self) {
        self.serve();
        self.deliver();
    }

    fn another_device(&mut self, event: Event) {
        self.ahead_of_the_queue(event);
        self.settle();
    }

    /// The bridge may take another device's event before what the window has queued.
    fn ahead_of_the_queue(&mut self, event: Event) {
        run(self.account.ctx.handle_sdk_event(Arc::new(event)));
        self.deliver();
    }

    fn list_chat(&mut self) {
        run(self.account.ctx.emit_chat_upserted(&self.chat));
        self.deliver();
    }

    fn is_listed(&self) -> bool {
        self.state.chats.iter().any(|chat| chat.id == self.chat)
    }

    fn receipts(&self) -> Vec<ReceiptStatus> {
        self.state.messages.iter().map(|m| m.receipt).collect()
    }

    fn attach(&mut self, contents: &[u8]) {
        let path = self.account.ctx.config.data_dir.join("queued.pdf");
        std::fs::write(&path, contents).expect("file");
        let _ = self
            .state
            .update(Message::AttachPreview(PreviewAction::Loaded {
                chat_id: self.chat.clone(),
                send_as: SendAs::Document,
                items: read_items(vec![path], SendAs::Document),
            }));
        let _ = self
            .state
            .update(Message::AttachPreview(PreviewAction::Send));
    }

    /// Serves the queue with an uploader that accepts the file holding `contents`.
    fn land_upload(&mut self, contents: &[u8]) {
        let uploader = Arc::new(GatedUploader::default());
        uploader.gate(contents).send(()).expect("gate");
        let deps = deps(&self.account, &uploader);
        run(async {
            while let Ok(command) = self.commands.try_recv() {
                match command {
                    BackendCommand::SendMediaFile {
                        chat_id,
                        path,
                        caption,
                        send_as,
                        quality,
                        temp_id,
                    } => {
                        let job = MediaSendJob {
                            chat_id,
                            temp_id,
                            path,
                            caption,
                            send_as,
                            quality,
                        };
                        self.account.ctx.spawn_media_send(job, deps.clone());
                    }
                    other => {
                        self.account.ctx.handle_command(other).await;
                    }
                }
            }
            while self.account.ctx.media_sends.join_next().await.is_some() {}
        });
        self.settle();
    }

    fn search(&mut self) {
        let _ = self
            .state
            .update(Message::SearchInChatChanged("hi".to_string()));
        let _ = self.state.update(Message::SubmitSearchInChat);
    }

    fn shown(&self) -> Vec<&str> {
        self.state.messages.iter().map(|m| m.id.as_ref()).collect()
    }

    fn stored(&self) -> Vec<String> {
        self.stored_at(self.chat.as_str())
    }

    fn stored_at(&self, address: &str) -> Vec<String> {
        let (messages, _) = self
            .account
            .ctx
            .store
            .query_messages(&ChatId::from(address), None, 50)
            .expect("messages");
        messages.iter().map(|m| m.id.to_string()).collect()
    }

    fn know_both_addresses(&self) {
        self.account
            .ctx
            .store
            .save_lid_numbers(&[(HIDDEN.to_string(), CHAT.to_string())])
            .expect("mapping");
    }

    /// Writes `message` to the cache under `address` without putting it on screen.
    fn file_away(&self, address: &str, message: UiMessage) {
        let message = UiMessage {
            chat_id: ChatId::from(address),
            ..message
        };
        self.account
            .ctx
            .store
            .upsert_message(&message, false)
            .expect("message");
    }

    fn found(&self) -> Vec<&str> {
        self.state
            .search_in_chat_results
            .iter()
            .map(|m| m.id.as_ref())
            .collect()
    }

    /// The ids listed under the media panel's tabs and in the Starred tab.
    fn listed(&self) -> [Vec<&str>; 4] {
        let index = self
            .state
            .library
            .media_index
            .as_ref()
            .expect("media index");
        [
            index.media.iter().map(|m| m.id.as_ref()).collect(),
            index.docs.iter().map(|m| m.id.as_ref()).collect(),
            index.links.iter().map(|l| l.message_id.as_ref()).collect(),
            self.state
                .starred_messages
                .iter()
                .map(|item| item.message.id.as_ref())
                .collect(),
        ]
    }
}

fn cleared_at(address: &str, delete_starred: bool, range: Option<i64>, mutated: i64) -> Event {
    let mut action = wa::sync_action_value::ClearChatAction::default();
    action.message_range = range
        .map(|through| whatsapp_rust::message_range(through, None, []))
        .into();
    Event::ClearChatUpdate(
        ClearChatUpdate::builder()
            .jid(jid(address))
            .delete_starred(delete_starred)
            .delete_media(false)
            .timestamp(wacore::time::from_secs(mutated).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build(),
    )
}

fn cleared(delete_starred: bool) -> Event {
    cleared_at(CHAT, delete_starred, Some(THROUGH), LATER + 1)
}

fn deleted_for_me_at(address: &str, message_id: &str) -> Event {
    scoped_delete_for_me(address, message_id, false, None)
}

fn scoped_delete_for_me(
    address: &str,
    message_id: &str,
    from_me: bool,
    participant: Option<Jid>,
) -> Event {
    Event::DeleteMessageForMeUpdate(
        DeleteMessageForMeUpdate::builder()
            .chat_jid(jid(address))
            .message_id(message_id.to_string())
            .from_me(from_me)
            .maybe_participant_jid(participant)
            .timestamp(wacore::time::now_utc())
            .action(Box::default())
            .from_full_sync(false)
            .build(),
    )
}

fn deleted_for_me(message_id: &str) -> Event {
    deleted_for_me_at(CHAT, message_id)
}

fn chat_deleted_at(address: &str, range: Option<i64>, mutated: i64) -> Event {
    let mut action = wa::sync_action_value::DeleteChatAction::default();
    action.message_range = range
        .map(|through| whatsapp_rust::message_range(through, None, []))
        .into();
    Event::DeleteChatUpdate(
        DeleteChatUpdate::builder()
            .jid(jid(address))
            .delete_media(false)
            .timestamp(wacore::time::from_secs(mutated).expect("timestamp"))
            .action(Box::new(action))
            .from_full_sync(false)
            .build(),
    )
}

fn chat_deleted(address: &str) -> Event {
    chat_deleted_at(address, Some(THROUGH), LATER + 1)
}

#[test]
fn a_clear_made_on_another_device_leaves_the_open_chat_with_what_the_store_kept() {
    for delete_starred in [false, true] {
        let mut desk = Desk::open(&format!("remote_clear_{delete_starred}"));
        desk.search();
        desk.settle();
        assert_eq!(desk.found(), [STARRED, PLAIN]);

        desk.another_device(cleared(delete_starred));

        assert_eq!(desk.shown(), [STARRED], "delete starred: {delete_starred}");
        assert_eq!(desk.found(), [STARRED], "delete starred: {delete_starred}");
        let warned = desk
            .state
            .toast_error
            .as_deref()
            .is_some_and(|error| error.contains("star times"));
        assert_eq!(warned, delete_starred);
    }
}

#[test]
fn a_delayed_clear_keeps_messages_starred_after_it_on_both_chat_addresses() {
    use wacore::types::events::StarUpdate;

    let mut desk = Desk::open_at("late_star_across_addresses", HIDDEN);
    desk.know_both_addresses();
    desk.arrive(desk.message("late-star-lid", THROUGH - 1));
    desk.file_away(CHAT, desk.message("late-star-phone", THROUGH - 1));
    desk.file_away(CHAT, desk.message("unstarred-phone", THROUGH - 1));

    let cleared_at_time = THROUGH + 2;
    let starred_at = wacore::time::from_secs(cleared_at_time + 1).unwrap();
    for (address, message_id) in [(HIDDEN, "late-star-lid"), (CHAT, "late-star-phone")] {
        let mut action = wa::sync_action_value::StarAction::default();
        action.starred = Some(true);
        desk.another_device(Event::StarUpdate(
            StarUpdate::builder()
                .chat_jid(jid(address))
                .message_id(message_id.to_string())
                .from_me(false)
                .timestamp(starred_at)
                .action_timestamp(starred_at)
                .from_full_sync(false)
                .action(Box::new(action))
                .build(),
        ));
    }

    desk.another_device(cleared_at(CHAT, true, Some(THROUGH), cleared_at_time));

    assert_eq!(desk.stored_at(HIDDEN), ["late-star-lid", STARRED]);
    assert_eq!(desk.stored_at(CHAT), ["late-star-phone"]);
    assert_eq!(desk.shown(), ["late-star-lid", STARRED]);
    assert!(desk.state.messages.iter().all(|message| message.is_starred));
    assert!(
        desk.state
            .toast_error
            .as_deref()
            .is_some_and(|error| error.contains("star times"))
    );
}

#[test]
fn a_removal_without_representable_coverage_preserves_both_addresses_and_the_open_window() {
    use wa::sync_action_value::{SyncActionMessage, SyncActionMessageRange};

    for kind in ["clear", "delete"] {
        for shape in ["absent", "empty", "system", "keys"] {
            let mut desk = Desk::open(&format!("uncertain_remote_{kind}_{shape}"));
            desk.know_both_addresses();
            desk.file_away(HIDDEN, desk.message("other-address", THROUGH));
            desk.arrive(desk.message("later", LATER));
            let original = desk.stored_at(CHAT);
            let mut event = if kind == "clear" {
                cleared_at(CHAT, true, None, LATER + 100)
            } else {
                chat_deleted_at(CHAT, None, LATER + 100)
            };
            let mut range = SyncActionMessageRange::default();
            match shape {
                "absent" | "empty" => {}
                "system" => {
                    range.last_message_timestamp = Some(LATER);
                    range.last_system_message_timestamp = Some(THROUGH);
                }
                "keys" => {
                    range.last_message_timestamp = Some(LATER);
                    let mut key = wa::MessageKey::default();
                    key.remote_jid = Some(CHAT.into());
                    key.id = Some(PLAIN.into());
                    key.from_me = Some(false);
                    let mut item = SyncActionMessage::default();
                    item.key = Some(key).into();
                    item.timestamp = Some(THROUGH);
                    range.messages.push(item);
                }
                _ => unreachable!(),
            }
            let scope = (shape != "absent").then_some(range);
            match &mut event {
                Event::ClearChatUpdate(update) => update.action.message_range = scope.into(),
                Event::DeleteChatUpdate(update) => update.action.message_range = scope.into(),
                _ => unreachable!(),
            }
            desk.another_device(event);
            assert_eq!(desk.stored_at(CHAT), original, "{kind}/{shape}");
            assert_eq!(desk.stored_at(HIDDEN), ["other-address"], "{kind}/{shape}");
            assert_eq!(desk.shown(), [PLAIN, STARRED, "later"], "{kind}/{shape}");
            assert_eq!(desk.state.active_chat_id.as_ref(), Some(&desk.chat));
        }
    }
}

#[test]
fn a_clear_takes_nothing_newer_than_what_it_covered() {
    let ways = [
        ("range", Some(THROUGH), LATER + 1),
        ("range_not_mutation_time", Some(THROUGH), THROUGH - 1),
    ];
    for (way, range, mutated) in ways {
        let mut desk = Desk::open(&format!("remote_clear_bound_{way}"));
        let _ = desk.state.update(Message::WindowFocusChanged(false));
        let newer = UiMessage {
            from_me: false,
            ..desk.message("m-3", LATER)
        };
        desk.arrive(newer);
        desk.account
            .ctx
            .store
            .upsert_reaction(&desk.chat, "m-3", CHAT, "👍", false, LATER)
            .expect("reaction");

        desk.another_device(cleared_at(CHAT, true, range, mutated));

        assert_eq!(desk.shown(), [STARRED, "m-3"], "{way}");
        assert_eq!(
            desk.state.messages.last().unwrap().reactions.len(),
            1,
            "{way}"
        );
        let chat = desk.account.ctx.store.get_chat_summary(&desk.chat);
        let unread = chat.expect("chat").map(|chat| chat.unread_count);
        assert_eq!(unread, Some(1), "{way}");
    }
}

#[test]
fn messages_still_being_sent_outlive_a_clear_made_elsewhere() {
    let mut desk = Desk::open("remote_clear_pending");
    let uploading = desk.pending("up-1");
    desk.arrive(uploading);
    let queued = desk.pending("temp-1");
    desk.show(queued);

    desk.another_device(cleared(true));

    assert_eq!(desk.shown(), [STARRED, "temp-1", "up-1"]);
    assert_eq!(desk.stored(), [STARRED, "up-1"]);
}

#[test]
fn messages_still_being_sent_outlive_a_clear_made_here() {
    let mut desk = Desk::open("local_clear_pending");
    let uploading = desk.pending("up-1");
    desk.arrive(uploading);

    let _ = desk.state.update(Message::ClearChat(desk.chat.clone()));
    assert_eq!(desk.shown(), ["up-1"]);
    desk.settle();

    assert_eq!(desk.shown(), ["up-1"]);
    assert!(desk.stored().contains(&"up-1".to_string()));
}

#[test]
fn a_clear_leaves_nothing_scrolled_to_or_waiting_to_be_read() {
    let mut desk = Desk::open("remote_clear_scroll");
    let _ = desk.state.update(Message::WindowFocusChanged(false));
    let _ = desk.state.update(Message::TimelineScrolled(500.0));
    let unseen = UiMessage {
        from_me: false,
        ..desk.message("m-3", THROUGH)
    };
    desk.arrive(unseen);
    assert_eq!(desk.state.jump_badge().unseen, 1);
    desk.state.unread_divider = Some(UnreadDivider {
        first_unread: Arc::from("m-3"),
        count: 1,
    });

    desk.another_device(cleared(false));

    assert_eq!(desk.state.scrolled_from_bottom, 0.0);
    assert_eq!(desk.state.jump_badge(), JumpBadge::default());
    assert_eq!(desk.state.unread_divider, None);
}

fn with_listed_messages(label: &str) -> Desk {
    let mut desk = Desk::open(label);
    let photo = desk.file("p-1", "photo.png", SendAs::Detect);
    let doc = desk.file("d-1", "report.pdf", SendAs::Document);
    let link = UiMessage {
        content: MessageContent::Text("https://example.com".to_string()),
        ..desk.message("l-1", THROUGH)
    };
    for message in [photo, doc, link] {
        desk.arrive(message);
    }
    let _ = desk.state.update(Message::SelectNavTab(NavTab::Starred));
    let _ = desk
        .state
        .update(Message::Chats(ChatsAction::LoadMediaIndex(
            desk.chat.clone(),
        )));
    desk.settle();
    assert_eq!(
        desk.listed(),
        [vec!["p-1"], vec!["d-1"], vec!["l-1"], vec![STARRED]]
    );
    desk
}

#[test]
fn what_another_device_deletes_leaves_the_media_panel_and_the_starred_list() {
    let mut desk = with_listed_messages("remote_delete_listed");

    for id in ["p-1", "d-1", "l-1", STARRED] {
        desk.another_device(deleted_for_me(id));
    }

    assert_eq!(desk.listed(), [Vec::<&str>::new(), vec![], vec![], vec![]]);
}

#[test]
fn a_clear_made_elsewhere_empties_the_media_panel_but_keeps_the_starred_list() {
    for delete_starred in [false, true] {
        let mut desk = with_listed_messages(&format!("remote_clear_listed_{delete_starred}"));

        desk.another_device(cleared(delete_starred));

        assert_eq!(desk.listed(), [vec![], vec![], vec![], vec![STARRED]]);
    }
}

#[test]
fn a_chat_deleted_elsewhere_leaves_the_starred_list() {
    let mut desk = with_listed_messages("remote_delete_chat_listed");

    desk.another_device(chat_deleted(CHAT));

    assert!(desk.state.starred_messages.is_empty());
}

#[test]
fn a_chat_deleted_elsewhere_keeps_what_it_did_not_cover_under_the_other_address() {
    let ways = [
        ("range", Some(THROUGH), LATER + 1),
        ("range_not_mutation_time", Some(THROUGH), THROUGH - 1),
    ];
    for (way, range, mutated) in ways {
        let mut desk = Desk::open(&format!("remote_delete_chat_bound_{way}"));
        desk.know_both_addresses();
        for message in [
            desk.message("old-1", THROUGH),
            desk.message("new-1", LATER),
            desk.pending("up-1"),
        ] {
            desk.file_away(HIDDEN, message);
        }

        desk.another_device(chat_deleted_at(CHAT, range, mutated));

        assert_eq!(desk.stored_at(HIDDEN), ["up-1", "new-1"], "{way}");
        assert!(desk.stored_at(CHAT).is_empty(), "{way}");
        assert_eq!(desk.state.active_chat_id, Some(ChatId::from(CHAT)), "{way}");
        assert!(desk.shown().is_empty(), "{way}");
        assert!(
            desk.state.chats.iter().any(|c| c.id.as_str() == HIDDEN),
            "{way}"
        );
    }
}

#[test]
fn the_open_chat_and_its_lists_keep_what_a_chat_delete_did_not_cover() {
    let mut desk = Desk::open_at("remote_delete_chat_open", HIDDEN);
    desk.know_both_addresses();
    desk.file_away(CHAT, desk.message("old-1", THROUGH));
    let old_photo = desk.file("p-old", "old.png", SendAs::Detect);
    let new_photo = UiMessage {
        timestamp: LATER,
        ..desk.file("p-new", "new.png", SendAs::Detect)
    };
    let starred = UiMessage {
        is_starred: true,
        ..desk.message("s-new", LATER)
    };
    let uploading = desk.pending("up-1");
    for message in [old_photo, new_photo, starred, uploading] {
        desk.arrive(message);
    }
    let _ = desk.state.update(Message::SelectNavTab(NavTab::Starred));
    let _ = desk
        .state
        .update(Message::Chats(ChatsAction::LoadMediaIndex(
            desk.chat.clone(),
        )));
    desk.settle();
    let _ = desk
        .state
        .update(Message::Selection(SelectionAction::Start(Some(Arc::from(
            "p-old",
        )))));
    let _ = desk
        .state
        .update(Message::Selection(SelectionAction::Toggle(Arc::from(
            "p-new",
        ))));

    desk.another_device(chat_deleted(CHAT));

    assert_eq!(desk.state.active_chat_id, Some(ChatId::from(HIDDEN)));
    assert_eq!(desk.shown(), ["up-1", "p-new", "s-new"]);
    assert_eq!(desk.stored(), ["up-1", "p-new", "s-new"]);
    assert!(desk.stored_at(CHAT).is_empty());
    assert_eq!(
        desk.listed(),
        [vec!["p-new"], vec![], vec![], vec!["s-new"]]
    );
    let selected = desk.state.selection.as_ref().map(|s| s.ids.clone());
    assert_eq!(selected, Some(vec![Arc::from("p-new")]));
}

#[test]
fn a_chat_delete_keeps_the_window_of_a_message_the_store_does_not_have_yet() {
    let mut desk = Desk::open("remote_delete_chat_unstored");
    desk.list_chat();
    let queued = desk.pending("temp-1");
    desk.show(queued);

    desk.another_device(chat_deleted(CHAT));

    assert_eq!(desk.state.active_chat_id, Some(desk.chat.clone()));
    assert_eq!(desk.shown(), ["temp-1"]);
    assert!(desk.is_listed());
}

#[test]
fn a_chat_delete_that_overtakes_a_queued_text_keeps_it_and_its_outcome_on_screen() {
    let mut desk = Desk::open("remote_delete_chat_queued_text");
    desk.list_chat();
    desk.state.type_draft("on my way");
    let _ = desk.state.update(Message::SendComposerMessage);

    desk.ahead_of_the_queue(chat_deleted(CHAT));
    assert_eq!(desk.receipts(), [ReceiptStatus::Pending]);

    desk.settle();
    assert_eq!(desk.state.active_chat_id, Some(desk.chat.clone()));
    assert_eq!(desk.receipts(), [ReceiptStatus::Failed]);
}

#[test]
fn a_queued_upload_outlives_a_chat_delete_and_leaves_the_chat_listed_once_sent() {
    for switched_away in [true, false] {
        let mut desk = Desk::open(&format!("remote_delete_chat_upload_{switched_away}"));
        desk.list_chat();
        desk.attach(b"queued");
        if switched_away {
            let other = ChatId::from("15550100002@s.whatsapp.net");
            let _ = desk.state.update(Message::SelectChat(other));
        }

        desk.ahead_of_the_queue(chat_deleted(CHAT));
        let _ = desk.state.update(Message::SelectChat(desk.chat.clone()));
        assert_eq!(desk.receipts(), [ReceiptStatus::Pending], "{switched_away}");

        desk.land_upload(b"queued");
        assert_eq!(desk.shown(), ["srv-1"], "{switched_away}");
        assert_eq!(desk.receipts(), [ReceiptStatus::Sent], "{switched_away}");
        assert_eq!(desk.stored(), ["srv-1"], "{switched_away}");
        assert!(desk.is_listed(), "{switched_away}");
    }
}

#[test]
fn a_removal_addressed_by_the_other_address_of_a_chat_applies_to_it() {
    for (filed, addressed) in [(CHAT, HIDDEN), (HIDDEN, CHAT)] {
        let label = if filed == CHAT { "by_lid" } else { "by_pn" };
        let open = |name: &str| {
            let desk = Desk::open_at(&format!("{name}_{label}"), filed);
            desk.account
                .ctx
                .store
                .save_lid_numbers(&[(HIDDEN.to_string(), CHAT.to_string())])
                .expect("mapping");
            desk
        };

        let mut desk = open("other_address_delete");
        desk.another_device(deleted_for_me_at(addressed, PLAIN));
        assert_eq!(desk.shown(), [STARRED], "{label}");

        let mut desk = open("other_address_clear");
        desk.another_device(cleared_at(addressed, true, Some(THROUGH), THROUGH));
        assert_eq!(desk.shown(), [STARRED], "{label}");
        assert_eq!(desk.stored(), [STARRED], "{label}");

        let mut desk = open("other_address_delete_chat");
        desk.another_device(chat_deleted(addressed));
        assert!(desk.state.active_chat_id.is_none(), "{label}");
        assert!(desk.stored().is_empty(), "{label}");
    }
}

#[test]
fn a_delete_confirmation_closes_once_nothing_selected_is_left() {
    let mut desk = Desk::open("remote_delete_confirming");
    let _ = desk
        .state
        .update(Message::Selection(SelectionAction::Start(Some(Arc::from(
            PLAIN,
        )))));
    let _ = desk
        .state
        .update(Message::Selection(SelectionAction::RequestDelete));
    assert!(
        desk.state
            .selection
            .as_ref()
            .is_some_and(|s| s.confirm_delete)
    );

    desk.another_device(deleted_for_me(PLAIN));

    assert!(
        !desk
            .state
            .selection
            .as_ref()
            .is_some_and(|s| s.confirm_delete)
    );
}

#[test]
fn answers_already_in_flight_do_not_restore_cleared_nonstarred_messages() {
    let mut desk = Desk::open("remote_clear_in_flight");
    desk.search();
    let today = crate::timefmt::wall_clock(wacore::time::now_secs()).date();
    let _ = desk
        .state
        .update(Message::HistoryJump(HistoryJumpAction::PickDay(today)));
    desk.serve();

    desk.another_device(cleared(true));

    assert_eq!(desk.shown(), [STARRED]);
    assert_eq!(desk.found(), [STARRED]);
}

#[test]
fn a_search_asked_for_just_before_a_clear_made_here_lists_nothing_old() {
    let mut desk = Desk::open("local_clear_in_flight");
    desk.search();
    let _ = desk.state.update(Message::ClearChat(desk.chat.clone()));

    desk.settle();

    assert!(desk.shown().is_empty());
    assert_eq!(desk.found(), [STARRED], "only what the store kept");
}

#[test]
fn a_delete_for_me_made_on_another_device_takes_the_message_off_screen() {
    let mut desk = Desk::open("remote_delete_for_me");
    let _ = desk
        .state
        .update(Message::Selection(SelectionAction::Start(Some(Arc::from(
            PLAIN,
        )))));
    desk.search();
    desk.serve();

    desk.another_device(deleted_for_me(PLAIN));

    assert_eq!(desk.shown(), [STARRED]);
    assert_eq!(desk.found(), [STARRED]);
    assert!(desk.state.selected_messages().is_empty());
    assert!(
        desk.state
            .selection
            .as_ref()
            .is_none_or(|selection| selection.ids.is_empty())
    );
}

#[test]
fn a_remote_delete_for_me_with_the_wrong_ownership_keeps_the_message() {
    let mut desk = Desk::open("remote_delete_wrong_ownership");
    desk.search();
    desk.serve();

    desk.another_device(scoped_delete_for_me(CHAT, PLAIN, true, None));

    assert_eq!(desk.shown(), [PLAIN, STARRED]);
    let mut found = desk.found();
    found.sort_unstable();
    assert_eq!(found, [PLAIN, STARRED]);
}

#[test]
fn a_remote_delete_for_me_without_a_cached_match_does_not_remove_a_visible_message() {
    let mut desk = Desk::open("remote_delete_no_cached_match");
    let visible_only = desk.message("only-on-screen", LATER);
    desk.show(visible_only);

    desk.another_device(deleted_for_me("only-on-screen"));

    assert_eq!(desk.shown(), [PLAIN, STARRED, "only-on-screen"]);
}

#[test]
fn a_remote_group_delete_for_me_requires_the_cached_author_or_its_known_alias() {
    const GROUP: &str = "120363000000001@g.us";
    const UNRELATED: &str = "15550100099@s.whatsapp.net";
    let mut desk = Desk::open_at("remote_delete_group_author", GROUP);
    let message = UiMessage {
        sender_jid: Arc::from(CHAT),
        ..desk.state.messages[0].clone()
    };
    desk.account
        .ctx
        .store
        .upsert_message(&message, false)
        .expect("store author");

    for participant in [None, Some(jid(UNRELATED)), Some(jid(HIDDEN))] {
        desk.another_device(scoped_delete_for_me(GROUP, PLAIN, false, participant));
        assert_eq!(desk.shown(), [PLAIN, STARRED]);
    }
    desk.know_both_addresses();
    desk.another_device(scoped_delete_for_me(GROUP, PLAIN, false, Some(jid(HIDDEN))));
    assert_eq!(desk.shown(), [STARRED]);
}
