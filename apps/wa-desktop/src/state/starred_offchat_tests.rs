//! Headless off-chat Starred regression with two fictional chats and no live backend.
use super::demo_seed::{CHAT_MAYA, CHAT_OWEN, DEMO_SELF_JID};
use super::*;
use crate::backend::test_support::temp_dir;
use crate::views::{root, test_support};
use iced_test::Simulator;

const COLLISION: &str = "fixture-same-id-227";
const OFF: &str = "Off-chat fixture A";
const OPEN: &str = "Open-chat fixture B";
const DRAFT: &str = "unsent fixture draft";

fn pair(label: &str) -> AppState {
    let mut s = test_support::demo_state(label); // CHAT_MAYA is open (B).
    let b = ChatId::from(CHAT_MAYA);
    let a = ChatId::from(CHAT_OWEN);
    assert_eq!(s.active_chat_id.as_ref(), Some(&b));
    assert!(s.backend.is_none());
    let _ = s.update(Message::WindowResized(1200.0, 800.0));
    let store = s.demo_store.as_mut().expect("demo store");
    for rows in store.messages_by_chat.values_mut() {
        for m in rows {
            m.is_starred = false;
        }
    }
    for details in store.details_by_chat.values_mut() {
        details.starred_count = 0;
    }
    for (chat, snippet, timestamp, sender, from_me) in [
        (&a, OFF, 2_000_000, DEMO_SELF_JID, true),
        (&b, OPEN, 1_000_000, CHAT_MAYA, false),
    ] {
        let message = UiMessage {
            id: Arc::from(COLLISION),
            chat_id: chat.clone(),
            sender_jid: Arc::from(sender),
            sender_name: Arc::from(if from_me { "Fixture self" } else { "Fixture B" }),
            sender_color_idx: 0,
            from_me,
            timestamp,
            content: MessageContent::Text(snippet.into()),
            receipt: ReceiptStatus::Read,
            is_edited: false,
            is_starred: true,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        store.messages_by_chat.insert(chat.clone(), vec![message]);
        store
            .details_by_chat
            .get_mut(chat)
            .expect("details")
            .starred_count = 1;
    }
    s.messages = store.messages_by_chat[&b].clone();
    s.active_details = store.details_by_chat.get(&b).cloned();
    let _ = s.update(Message::StartReply(QuotedMessage {
        message_id: Arc::from(COLLISION),
        sender_name: Arc::from(OPEN),
        sender_color_idx: 0,
        preview: OPEN.into(),
        media_badge: None,
        sender_jid: Some(Arc::clone(&b.0)),
        origin_chat: None,
    }));
    s.type_draft(DRAFT);
    s.composer.perform(text_editor::Action::SelectAll);
    let _ = s.update(Message::SelectNavTab(NavTab::Starred));
    assert_eq!(s.starred_messages.len(), 2);
    assert_eq!(s.composer.content().selection().as_deref(), Some(DRAFT));
    s
}

fn assert_stars(s: &AppState, a_star: bool) {
    let store = s.demo_store.as_ref().expect("demo-only");
    let expected_owners: &[&str] = if a_star {
        &[CHAT_OWEN, CHAT_MAYA]
    } else {
        &[CHAT_MAYA]
    };
    assert_eq!(
        s.starred_messages
            .iter()
            .map(|item| item.chat_id.as_str())
            .collect::<Vec<_>>()
            .as_slice(),
        expected_owners,
        "projected exact owners in newest-first order",
    );
    for (chat, body, want) in [(CHAT_OWEN, OFF, a_star), (CHAT_MAYA, OPEN, true)] {
        let chat = ChatId::from(chat);
        let rows = &store.messages_by_chat[&chat];
        assert_eq!(rows.len(), 1, "message present, not deleted or sent");
        assert_eq!(rows[0].chat_id, chat);
        assert_eq!(rows[0].id.as_ref(), COLLISION);
        assert_eq!(rows[0].content, MessageContent::Text(body.into()));
        assert_eq!(rows[0].is_starred, want);
        assert_eq!(store.details_by_chat[&chat].starred_count, u32::from(want));
        let mut projected = s.starred_messages.iter().filter(|i| i.chat_id == chat);
        assert_eq!(
            projected.next().map(|i| &i.message),
            want.then_some(&rows[0]),
        );
        assert!(
            projected.next().is_none(),
            "one projection per fixture owner"
        );
    }
}

struct Conversation {
    messages: Vec<UiMessage>,
    quote: ComposerMode,
    unread: u32,
    pending_reads: read_receipts::PendingReads,
    scroll: f32,
    draft_revision: u64,
}

impl Conversation {
    fn snapshot(s: &AppState) -> Self {
        Self {
            messages: s.messages.clone(),
            quote: s.composer_mode.clone(),
            unread: s.total_unread,
            pending_reads: s.pending_reads.clone(),
            scroll: s.scrolled_from_bottom,
            draft_revision: s.draft_generation,
        }
    }

    fn assert_stayed(&self, s: &AppState) {
        assert_eq!(s.nav_tab, NavTab::Starred);
        assert_eq!(s.active_chat_id.as_ref(), Some(&ChatId::from(CHAT_MAYA)));
        assert_eq!(s.messages, self.messages);
        assert_eq!(s.composer_mode, self.quote);
        assert_eq!(s.composer.text(), DRAFT);
        assert_eq!(s.composer.content().selection().as_deref(), Some(DRAFT));
        assert_eq!(s.total_unread, self.unread);
        assert_eq!(s.pending_reads, self.pending_reads);
        assert_eq!(s.scrolled_from_bottom, self.scroll);
        assert_eq!(s.draft_generation, self.draft_revision);
        assert_eq!(
            s.active_details
                .as_ref()
                .expect("open details")
                .starred_count,
            1,
        );
    }
}

#[test]
fn starred_offchat_control_click_routes_the_fictional_row_to_its_own_chat() {
    let s = pair("starred-collision-control");
    assert_stars(&s, true);
    assert!(!test_support::shows_label(&s, "Unstar"));
    let mut ui = Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), root(&s));
    ui.click(OFF).expect("ordinary off-chat row click");
    let actions: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(actions.as_slice(), [Message::SelectChat(c)] if c == &ChatId::from(CHAT_OWEN)),
    );
}

// Offline proof only; never enabled by a production view or reducer. The fixture
// intentionally supports *off-chat* rows; the transcript of the active chat
// is not touched. Tickets are pointer identities, never equal by row content.
struct ArmedDemoRow {
    ticket: Arc<()>,
    epoch: Arc<()>,
    message: UiMessage,
}

#[derive(Default)]
struct DemoOffChatMenu {
    armed: Option<ArmedDemoRow>,
}

impl DemoOffChatMenu {
    fn row<'a>(s: &'a AppState, chat: &ChatId, id: &str) -> Option<&'a UiMessage> {
        if !matches!(s.config.demo_mode, DemoMode::DemoChats)
            || s.backend.is_some()
            || s.nav_tab != NavTab::Starred
            || s.active_chat_id.as_ref() == Some(chat)
        {
            return None;
        }
        let store = s.demo_store.as_ref()?;
        let rows = store.messages_by_chat.get(chat)?;
        let mut matching = rows.iter().filter(|m| m.id.as_ref() == id);
        let m = matching.next()?;
        if matching.next().is_some() || !m.is_starred || &m.chat_id != chat {
            return None;
        }
        let mut projections = s
            .starred_messages
            .iter()
            .filter(|i| &i.chat_id == chat && i.message.id.as_ref() == id);
        let shown = projections.next()?;
        (projections.next().is_none() && &shown.message == m).then_some(m)
    }

    fn open(&mut self, s: &AppState, chat: &ChatId, id: &str) -> Option<Arc<()>> {
        self.open_for_projection(s, &s.starred_projection_epoch, chat, id)
    }

    // An actual view would capture `rendered` when it creates the row action.
    fn open_for_projection(
        &mut self,
        s: &AppState,
        rendered: &Arc<()>,
        chat: &ChatId,
        id: &str,
    ) -> Option<Arc<()>> {
        if !Arc::ptr_eq(rendered, &s.starred_projection_epoch) {
            return None;
        }
        let shown = Self::row(s, chat, id)?.clone();
        let ticket = Arc::new(());
        self.armed = Some(ArmedDemoRow {
            ticket: Arc::clone(&ticket),
            epoch: Arc::clone(rendered),
            message: shown,
        });
        Some(ticket)
    }

    fn matches(&self, s: &AppState, ticket: &Arc<()>) -> bool {
        self.armed.as_ref().is_some_and(|armed| {
            Arc::ptr_eq(&armed.ticket, ticket)
                && Arc::ptr_eq(&armed.epoch, &s.starred_projection_epoch)
        })
    }

    fn cancel(&mut self, s: &AppState, ticket: &Arc<()>) -> bool {
        if !self.matches(s, ticket) {
            return false;
        }
        self.armed = None;
        true
    }

    fn clear(&mut self, s: &mut AppState, ticket: &Arc<()>) -> bool {
        if !self.matches(s, ticket) {
            return false;
        }
        let shown = self.armed.take().expect("checked armed menu").message;
        let chat = &shown.chat_id;
        if Self::row(s, chat, shown.id.as_ref()) != Some(&shown) {
            return false;
        }
        let Some(store) = s.demo_store.as_mut() else {
            return false;
        };
        let Some(details) = store.details_by_chat.get_mut(chat) else {
            return false;
        };
        if &details.chat_id != chat {
            return false;
        }
        let Some(rows) = store.messages_by_chat.get_mut(chat) else {
            return false;
        };
        let Some(m) = rows.iter_mut().find(|m| m.id == shown.id) else {
            return false;
        };
        m.is_starred = false;
        details.starred_count = rows.iter().filter(|m| m.is_starred).count() as u32;
        s.sync_demo_starred();
        true
    }
}

#[test]
fn starred_demo_proto_cancel_reopen_replay_never_targets_active_collision() {
    let mut s = pair("starred-proto-cancel-reopen");
    let mut menu = DemoOffChatMenu::default();
    let a = ChatId::from(CHAT_OWEN);
    let b = ChatId::from(CHAT_MAYA);
    let old = Conversation::snapshot(&s);
    assert!(menu.open(&s, &b, COLLISION).is_none()); // off-chat-only scope
    let stale = menu.open(&s, &a, COLLISION).unwrap();
    assert!(menu.cancel(&s, &stale));
    let fresh = menu.open(&s, &a, COLLISION).unwrap();
    assert!(!menu.clear(&mut s, &stale));
    assert_stars(&s, true);
    assert!(menu.clear(&mut s, &fresh));
    assert!(!menu.clear(&mut s, &fresh));
    assert!(menu.open(&s, &a, COLLISION).is_none());
    assert_stars(&s, false);
    old.assert_stayed(&s);
}

#[test]
fn starred_demo_proto_rejects_projection_drift_duplicates_and_live_boundary() {
    let mut s = pair("starred-proto-drift");
    let mut menu = DemoOffChatMenu::default();
    let a = ChatId::from(CHAT_OWEN);
    let t = menu.open(&s, &a, COLLISION).unwrap();
    s.starred_messages[0].message.content = MessageContent::Text("different".into());
    assert!(!menu.clear(&mut s, &t));
    assert!(menu.open(&s, &a, COLLISION).is_none());
    s.sync_demo_starred();
    assert_stars(&s, true);
    let duplicate = s.starred_messages[0].clone();
    s.starred_messages.push(duplicate);
    assert!(menu.open(&s, &a, COLLISION).is_none());
    s.sync_demo_starred();
    let t = menu.open(&s, &a, COLLISION).unwrap();
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("starred-proto-no-dispatch")).unwrap();
    s.backend = Some(backend); // no running worker and still DemoChats
    assert!(!menu.clear(&mut s, &t));
    assert!(commands.try_recv().is_err());
    s.backend = None;
    s.config.demo_mode = DemoMode::Live; // independent guard, never boots live
    assert!(menu.open(&s, &a, COLLISION).is_none());
    assert_stars(&s, true);
}

#[test]
fn starred_demo_proto_same_rows_after_refresh_reject_old_actions() {
    let mut s = pair("starred-proto-same-rows-refresh");
    let old = Conversation::snapshot(&s);
    let a = ChatId::from(CHAT_OWEN);
    let mut menu = DemoOffChatMenu::default();
    let epoch = Arc::clone(&s.starred_projection_epoch);
    let stale = menu.open_for_projection(&s, &epoch, &a, COLLISION).unwrap();

    s.sync_demo_starred();
    assert_stars(&s, true); // identical values, different projection incarnation
    assert!(!Arc::ptr_eq(&s.starred_projection_epoch, &epoch));
    assert!(!menu.clear(&mut s, &stale)); // before another menu is opened
    let fresh = menu.open(&s, &a, COLLISION).unwrap();
    assert!(
        menu.open_for_projection(&s, &epoch, &a, COLLISION)
            .is_none()
    );
    assert!(!menu.cancel(&s, &stale));
    assert!(menu.clear(&mut s, &fresh));
    assert!(!menu.clear(&mut s, &fresh));
    assert_stars(&s, false);
    old.assert_stayed(&s);
}

#[test]
fn starred_demo_proto_revisit_same_tab_and_chats_round_trip_drop_old_menu() {
    for leave_first in [false, true] {
        let mut s = pair("starred-proto-same-tab");
        let old = Conversation::snapshot(&s);
        let a = ChatId::from(CHAT_OWEN);
        let mut menu = DemoOffChatMenu::default();
        let first = menu.open(&s, &a, COLLISION).unwrap();
        if leave_first {
            let _ = s.update(Message::SelectNavTab(NavTab::Chats));
        }
        let _ = s.update(Message::SelectNavTab(NavTab::Starred));
        assert!(!menu.clear(&mut s, &first));
        assert_stars(&s, true);
        let now = menu.open(&s, &a, COLLISION).unwrap();
        assert!(menu.cancel(&s, &now));
        assert!(!menu.clear(&mut s, &now));
        old.assert_stayed(&s);
    }
}
