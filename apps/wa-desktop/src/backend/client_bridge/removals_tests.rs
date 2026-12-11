//! A window and a bridge over one store, exchanging real commands and events.

use super::super::session_end::tests::{Account, linked_account, run};
use crate::backend::BackendHandle;
use crate::backend::test_support::temp_dir;
use crate::model::{BackendCommand, ChatId, MessageContent, ThemeMode, UiMessage};
use crate::state::history_jump::HistoryJumpAction;
use crate::state::selection::SelectionAction;
use crate::state::{AppState, Message};
use crate::views::test_support::demo_state_with;
use async_channel::Receiver;
use std::sync::Arc;
use wacore::types::events::{ClearChatUpdate, DeleteMessageForMeUpdate, Event};
use wacore_binary::Jid;

const CHAT: &str = "15550100001@s.whatsapp.net";
const PLAIN: &str = "m-1";
const STARRED: &str = "m-2";

struct Desk {
    account: Account,
    state: AppState,
    commands: Receiver<BackendCommand>,
}

fn chat() -> ChatId {
    ChatId::from(CHAT)
}

fn jid() -> Jid {
    CHAT.parse().expect("jid")
}

impl Desk {
    /// The chat open on a plain and a starred message.
    fn open(label: &str) -> Self {
        let account = linked_account(label);
        let first = account
            .ctx
            .store
            .query_messages(&chat(), None, 1)
            .expect("messages")
            .0
            .remove(0);
        let starred = UiMessage {
            id: Arc::from(STARRED),
            timestamp: first.timestamp + 1,
            content: MessageContent::Text("hi again".to_string()),
            is_starred: true,
            ..first
        };
        account
            .ctx
            .store
            .upsert_message(&starred, false)
            .expect("starred message");
        let mut state = demo_state_with(label, ThemeMode::Dark, false);
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(&format!("{label}_window")))
                .expect("backend");
        state.go_live(backend);
        let mut desk = Self {
            account,
            state,
            commands,
        };
        let _ = desk.state.update(Message::SelectChat(chat()));
        desk.settle();
        assert_eq!(desk.shown(), [PLAIN, STARRED]);
        desk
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
        run(self.account.ctx.handle_sdk_event(Arc::new(event)));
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

    fn found(&self) -> Vec<&str> {
        self.state
            .search_in_chat_results
            .iter()
            .map(|m| m.id.as_ref())
            .collect()
    }
}

fn cleared(delete_starred: bool) -> Event {
    Event::ClearChatUpdate(
        ClearChatUpdate::builder()
            .jid(jid())
            .delete_starred(delete_starred)
            .delete_media(false)
            .timestamp(wacore::time::now_utc())
            .action(Box::default())
            .from_full_sync(false)
            .build(),
    )
}

fn deleted_for_me(message_id: &str) -> Event {
    Event::DeleteMessageForMeUpdate(
        DeleteMessageForMeUpdate::builder()
            .chat_jid(jid())
            .message_id(message_id.to_string())
            .from_me(false)
            .timestamp(wacore::time::now_utc())
            .action(Box::default())
            .from_full_sync(false)
            .build(),
    )
}

#[test]
fn a_clear_made_on_another_device_leaves_the_open_chat_with_what_the_store_kept() {
    for (delete_starred, kept) in [(false, vec![STARRED]), (true, Vec::new())] {
        let mut desk = Desk::open(&format!("remote_clear_{delete_starred}"));
        desk.search();
        desk.settle();
        assert_eq!(desk.found(), [STARRED, PLAIN]);

        desk.another_device(cleared(delete_starred));
        desk.deliver();

        assert_eq!(desk.shown(), kept, "delete starred: {delete_starred}");
        assert!(desk.found().is_empty(), "delete starred: {delete_starred}");
    }
}

#[test]
fn answers_still_on_the_way_when_another_device_clears_the_chat_list_nothing_old() {
    let mut desk = Desk::open("remote_clear_in_flight");
    desk.search();
    let today = crate::timefmt::wall_clock(wacore::time::now_secs()).date();
    let _ = desk
        .state
        .update(Message::HistoryJump(HistoryJumpAction::PickDay(today)));
    desk.serve();

    desk.another_device(cleared(true));
    desk.deliver();

    assert!(desk.shown().is_empty());
    assert!(desk.found().is_empty());
}

#[test]
fn a_search_asked_for_just_before_a_clear_made_here_lists_nothing_old() {
    let mut desk = Desk::open("local_clear_in_flight");
    desk.search();
    let _ = desk.state.update(Message::ClearChat(chat()));

    desk.settle();

    assert!(desk.shown().is_empty());
    assert!(desk.found().is_empty());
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
    desk.deliver();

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
