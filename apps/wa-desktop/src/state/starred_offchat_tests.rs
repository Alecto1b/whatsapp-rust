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
    assert!(test_support::shows_label(&s, "Unstar (demo)"));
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

fn click_demo_offchat(s: &AppState, label: &str) -> Message {
    let mut ui = Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), root(s));
    ui.click(label).expect("visible demo-only row action");
    let actions: Vec<_> = ui.into_messages().collect();
    assert_eq!(actions.len(), 1, "one click, no ordinary row navigation");
    assert!(matches!(&actions[0], Message::DemoOffChatUnstar(_)));
    actions.into_iter().next().unwrap()
}

fn open_demo_unstar(s: &mut AppState) {
    let open = click_demo_offchat(s, "Unstar (demo)");
    let _ = s.update(open);
    assert!(test_support::shows_label(s, "Confirm unstar (demo)"));
}

#[test]
fn actual_demo_unstar_only_changes_offchat_star_and_retires_its_warm_page() {
    let mut s = pair("starred-offchat-real-widget");
    let a = ChatId::from(CHAT_OWEN);
    let b = ChatId::from(CHAT_MAYA);
    let messages_a = s.demo_store.as_ref().unwrap().messages_by_chat[&a].clone();
    let messages_b = s.demo_store.as_ref().unwrap().messages_by_chat[&b].clone();
    s.keep_warm(a.clone(), messages_a, false);
    s.keep_warm(b.clone(), messages_b.clone(), false);
    let old = Conversation::snapshot(&s);
    open_demo_unstar(&mut s);
    assert_stars(&s, true);
    old.assert_stayed(&s);
    let confirm = click_demo_offchat(&s, "Confirm unstar (demo)");
    let _ = s.update(confirm.clone());
    let _ = s.update(confirm);
    assert_stars(&s, false);
    old.assert_stayed(&s);
    assert!(
        !s.warm.contains_key(&a),
        "retire only the off-chat stale star page"
    );
    assert_eq!(s.warm[&b].messages(), messages_b.as_slice());
    assert!(
        !test_support::shows_label(&s, "Unstar (demo)"),
        "remaining active-chat row is not eligible"
    );
    assert!(s.backend.is_none());
}

#[test]
fn actual_demo_unstar_cancel_reopen_never_replays_old_open_or_confirm() {
    let mut s = pair("starred-offchat-real-cancel-reopen");
    let old = Conversation::snapshot(&s);
    let opener = click_demo_offchat(&s, "Unstar (demo)");
    let _ = s.update(opener.clone());
    let stale_confirm = click_demo_offchat(&s, "Confirm unstar (demo)");
    let stale_cancel = click_demo_offchat(&s, "Cancel unstar");
    let _ = s.update(stale_cancel.clone());
    assert_stars(&s, true);
    let _ = s.update(opener);
    assert!(
        !test_support::shows_label(&s, "Confirm unstar (demo)"),
        "old opener retired"
    );
    open_demo_unstar(&mut s);
    let fresh = click_demo_offchat(&s, "Confirm unstar (demo)");
    let _ = s.update(stale_cancel);
    let _ = s.update(stale_confirm);
    assert!(
        test_support::shows_label(&s, "Confirm unstar (demo)"),
        "replacement menu stays open"
    );
    assert_stars(&s, true);
    let _ = s.update(fresh);
    assert_stars(&s, false);
    old.assert_stayed(&s);
}

#[test]
fn actual_demo_unstar_projection_and_seed_same_values_do_not_restore_old_ticket() {
    let mut s = pair("starred-offchat-real-epoch");
    let old = Conversation::snapshot(&s);
    let stale_open = click_demo_offchat(&s, "Unstar (demo)");
    open_demo_unstar(&mut s);
    let stale_confirm = click_demo_offchat(&s, "Confirm unstar (demo)");
    s.sync_demo_starred(); // same values, new projection token
    let _ = s.update(stale_open);
    let _ = s.update(stale_confirm);
    assert_stars(&s, true);
    open_demo_unstar(&mut s);
    let stale_seed = click_demo_offchat(&s, "Confirm unstar (demo)");
    let old_seed = s
        .demo_store
        .as_mut()
        .unwrap()
        .offchat_unstar_seed
        .replace(Arc::new(()))
        .unwrap();
    let _ = s.update(Message::ToggleTheme);
    s.demo_store.as_mut().unwrap().offchat_unstar_seed = Some(old_seed);
    let _ = s.update(Message::ToggleTheme);
    let _ = s.update(stale_seed);
    assert_stars(&s, true);
    open_demo_unstar(&mut s);
    let fresh = click_demo_offchat(&s, "Confirm unstar (demo)");
    let _ = s.update(fresh);
    assert_stars(&s, false);
    old.assert_stayed(&s);
}

#[test]
fn actual_demo_unstar_rejects_duplicate_and_locked_target_after_menu_render() {
    let mut s = pair("starred-offchat-real-mismatch");
    let old = Conversation::snapshot(&s);
    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");
    let duplicate = s.starred_messages[0].clone();
    s.starred_messages.push(duplicate);
    let _ = s.update(stale);
    assert!(!test_support::shows_label(&s, "Unstar (demo)"));
    assert!(
        s.demo_store.as_ref().unwrap().messages_by_chat[&ChatId::from(CHAT_OWEN)][0].is_starred
    );
    s.sync_demo_starred();
    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");
    s.chats
        .iter_mut()
        .find(|r| r.id.as_str() == CHAT_OWEN)
        .unwrap()
        .is_locked = true;
    let _ = s.update(stale);
    assert!(!test_support::shows_label(&s, "Unstar (demo)"));
    assert_stars(&s, true);
    old.assert_stayed(&s);
}

#[test]
fn actual_demo_unstar_cannot_reach_fake_backend_or_live_mode_and_never_revives() {
    let mut s = pair("starred-offchat-real-mock-backend");
    let old = Conversation::snapshot(&s);
    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");
    let (backend, commands) =
        BackendHandle::with_command_receiver(&temp_dir("starred-offchat-real-sink")).unwrap();
    s.backend = Some(backend);
    let _ = s.update(stale.clone());
    assert!(commands.try_recv().is_err());
    assert_stars(&s, true);
    assert!(!test_support::shows_label(&s, "Unstar (demo)"));
    s.config.demo_mode = DemoMode::Live;
    let _ = s.update(stale.clone());
    assert!(commands.try_recv().is_err());
    assert_stars(&s, true);
    s.config.demo_mode = DemoMode::DemoChats;
    s.backend = None;
    let _ = s.update(Message::ToggleTheme);
    let _ = s.update(stale);
    assert_stars(&s, true);
    old.assert_stayed(&s);
}

#[test]
fn actual_demo_unstar_nav_and_foreign_owner_retire_queued_action() {
    let mut s = pair("starred-offchat-real-owner-nav");
    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");
    let _ = s.update(Message::SelectNavTab(NavTab::Chats));
    let _ = s.update(Message::SelectNavTab(NavTab::Starred));
    let _ = s.update(stale);
    assert_stars(&s, true);

    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");
    let original = s.auth.clone();
    let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        AuthState::Connected {
            self_jid: Arc::from("15550100099@s.whatsapp.net"),
            self_name: "Other fictional".into(),
            self_about: String::new(),
        },
    ))));
    let _ = s.update(stale.clone());
    assert!(!test_support::shows_label(&s, "Unstar (demo)"));
    let _ = s.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
        original,
    ))));
    let _ = s.update(Message::SelectNavTab(NavTab::Starred));
    let _ = s.update(stale);
    assert_stars(&s, true);

    // An explicit logout retires the action with no linked account or real device.
    let mut s = pair("starred-offchat-real-logout");
    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");
    let _ = s.update(Message::Logout);
    let _ = s.update(stale);
    assert!(
        s.demo_store.as_ref().unwrap().messages_by_chat[&ChatId::from(CHAT_OWEN)][0].is_starred
    );
    assert!(s.backend.is_none());
}

#[test]
fn actual_escape_key_dismisses_only_demo_unstar_and_retires_old_confirm() {
    use iced::keyboard::{Modifiers, key::Named};
    let mut s = pair("starred-offchat-escape-key");
    let old = Conversation::snapshot(&s);
    assert!(matches!(s.composer_mode, ComposerMode::ReplyingTo(_)));
    open_demo_unstar(&mut s);
    let stale = click_demo_offchat(&s, "Confirm unstar (demo)");

    // Simulator drives the actual keyboard event through the rendered root.
    // Escape is a plain application shortcut: mirror its registered event
    // subscription with the real widget-capture status (not a hand-built
    // reducer message).
    let [escape] = test_support::press(Named::Escape, Modifiers::empty());
    let mut ui = Simulator::with_size(iced::Settings::default(), (1200.0, 800.0), root(&s));
    let statuses = ui.simulate([escape.clone()]);
    assert_eq!(statuses.len(), 1);
    let mut messages: Vec<_> = ui.into_messages().collect();
    if let Some(shortcut) = shortcuts::from_event(escape, statuses[0], iced::window::Id::unique()) {
        messages.push(shortcut);
    }
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Shortcut(Shortcut::Escape)] | [Message::EscapePressed]
        ),
        "one real Escape path, no ordinary chat action: {messages:?}"
    );
    for message in messages {
        let _ = s.update(message);
    }

    assert!(!test_support::shows_label(&s, "Confirm unstar (demo)"));
    assert!(test_support::shows_label(&s, "Unstar (demo)"));
    assert_stars(&s, true);
    old.assert_stayed(&s);
    assert!(s.backend.is_none(), "no live backend or command dispatch");

    open_demo_unstar(&mut s);
    let fresh = click_demo_offchat(&s, "Confirm unstar (demo)");
    let _ = s.update(stale);
    assert!(test_support::shows_label(&s, "Confirm unstar (demo)"));
    assert_stars(&s, true);
    old.assert_stayed(&s);
    let _ = s.update(fresh);
    assert_stars(&s, false);
    old.assert_stayed(&s);
}

// Unlike pair(), this visual acceptance path uses the untouched populated
// desktop demo: all fourteen chats, their real preview histories and all four
// seeded bookmarks. The only mutation is the explicit local Unstar confirm.
fn full_starred_render_settings() -> iced::Settings {
    use crate::theme::{UI_FONT, UI_FONT_FILES};
    iced::Settings {
        default_font: UI_FONT,
        fonts: UI_FONT_FILES.into_iter().map(Into::into).collect(),
        ..Default::default()
    }
}

fn full_starred_simulator(state: &AppState, size: (u32, u32)) -> Simulator<'_, Message> {
    Simulator::with_size(
        full_starred_render_settings(),
        (size.0 as f32, size.1 as f32),
        root(state),
    )
}

fn fully_visible_starred_text(ui: &mut Simulator<'_, Message>, label: &str) -> iced::Rectangle {
    let target = ui.find(label).expect("actual rendered label");
    let raw = target.bounds();
    let visible = target
        .visible_bounds()
        .expect("label inside scroll viewport");
    assert!(
        raw.width > 0.0
            && raw.height > 0.0
            && visible.width + 0.5 >= raw.width
            && visible.height + 0.5 >= raw.height,
        "{label} clipped: {raw:?} vs {visible:?}",
    );
    visible
}

fn actual_settings_starred_navigation(state: &mut AppState, size: (u32, u32)) {
    use crate::theme::{layout, spacing};
    use iced::{Event, mouse};

    // The settings rail uses an icon rather than permanently visible text.
    // Its button is between Media and Profile in the bottom group; point at
    // its center from the actual rail layout, then demand the real callback.
    let rail = if state.is_narrow_single_pane() {
        layout::NAV_RAIL_COMPACT_WIDTH
    } else {
        layout::NAV_RAIL_WIDTH
    };
    let profile_button = layout::AVATAR_SM + 2.0 * spacing::XS;
    let settings_center = size.1 as f32 - spacing::MD - profile_button - 8.0 - 20.0;
    let mut ui = full_starred_simulator(state, size);
    ui.point_at((rail / 2.0, settings_center));
    let _ = ui.simulate(iced_test::simulator::click());
    let actions: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(
            actions.as_slice(),
            [Message::SelectNavTab(NavTab::Settings)]
        ),
        "actual Settings rail click: {actions:?}",
    );
    for action in actions {
        let _ = state.update(action);
    }
    assert_eq!(state.nav_tab, NavTab::Settings);

    // Settings' Starred messages row sits below several other rows. At the
    // minimum height, scroll the actual settings list; do not inject its
    // SelectNavTab action if the row is below the viewport.
    let mut ui = full_starred_simulator(state, size);
    for _ in 0..5 {
        let row = ui.find("Starred messages").expect("settings row mounted");
        let raw = row.bounds();
        if row.visible_bounds().is_some_and(|visible| {
            visible.width + 0.5 >= raw.width && visible.height + 0.5 >= raw.height
        }) {
            break;
        }
        ui.point_at((rail + 120.0, size.1 as f32 - 100.0));
        let _ = ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: -3.0 },
        })]);
    }
    fully_visible_starred_text(&mut ui, "Starred messages");
    ui.click("Starred messages")
        .expect("actual visible Settings row");
    let actions: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(actions.as_slice(), [Message::SelectNavTab(NavTab::Starred)]),
        "one real Starred entry, no chat navigation: {actions:?}",
    );
    for action in actions {
        let _ = state.update(action);
    }
    assert_eq!(state.nav_tab, NavTab::Starred);
}

fn click_full_starred_action(state: &AppState, size: (u32, u32), label: &str) -> Message {
    let mut ui = full_starred_simulator(state, size);
    fully_visible_starred_text(&mut ui, label);
    ui.click(label).expect("actual visible bookmark action");
    let actions: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(actions.as_slice(), [Message::DemoOffChatUnstar(_)]),
        "one off-chat bookmark action, not chat navigation or sending: {actions:?}"
    );
    actions.into_iter().next().unwrap()
}

fn full_open_and_check_controls(state: &mut AppState, size: (u32, u32), item: &StarredMessageItem) {
    use crate::theme::layout;
    use crate::views::geometry;
    let opener = click_full_starred_action(state, size, "Unstar (demo)");
    let _ = state.update(opener);
    assert!(
        state.demo_offchat_menu_actions(item).is_some(),
        "actual first eligible physical row owns the inline disclosure",
    );
    let mut ui = full_starred_simulator(state, size);
    let prompt = fully_visible_starred_text(&mut ui, "Remove this bookmark? (demo)");
    let cancel = fully_visible_starred_text(&mut ui, "Cancel unstar");
    let confirm = fully_visible_starred_text(&mut ui, "Confirm unstar (demo)");
    let (left, right) = if let Some(pane) = geometry::chat_list_width(size.0 as f32) {
        let left = layout::NAV_RAIL_WIDTH + geometry::DIVIDER_WIDTH;
        (left, left + pane)
    } else {
        (
            layout::NAV_RAIL_COMPACT_WIDTH + geometry::DIVIDER_WIDTH,
            size.0 as f32,
        )
    };
    for rect in [prompt, cancel, confirm] {
        assert!(
            rect.x >= left - 0.5
                && rect.x + rect.width <= right + 0.5
                && rect.y >= 0.0
                && rect.y + rect.height <= size.1 as f32 + 0.5,
            "bookmark label extends outside its sidebar: {rect:?}, {left}..{right}",
        );
    }
    assert!(
        cancel.x + cancel.width <= confirm.x + 0.5
            || confirm.x + confirm.width <= cancel.x + 0.5
            || cancel.y + cancel.height <= confirm.y + 0.5
            || confirm.y + confirm.height <= cancel.y + 0.5,
        "Cancel and Confirm labels overlap: {cancel:?}, {confirm:?}",
    );
}

fn full_starred_escape(state: &mut AppState, size: (u32, u32)) {
    use iced::keyboard::{Modifiers, key::Named};
    let [escape] = test_support::press(Named::Escape, Modifiers::empty());
    let mut ui = full_starred_simulator(state, size);
    let statuses = ui.simulate([escape.clone()]);
    assert_eq!(statuses.len(), 1);
    let mut actions: Vec<_> = ui.into_messages().collect();
    if let Some(shortcut) = shortcuts::from_event(escape, statuses[0], iced::window::Id::unique()) {
        actions.push(shortcut);
    }
    assert!(
        matches!(
            actions.as_slice(),
            [Message::Shortcut(Shortcut::Escape)] | [Message::EscapePressed]
        ),
        "the real Escape closes only disclosure: {actions:?}"
    );
    for action in actions {
        let _ = state.update(action);
    }
}

fn capture_full_starred_stage(
    state: &AppState,
    size: (u32, u32),
    output: Option<&std::path::Path>,
    stage: &str,
) {
    let Some(output) = output else { return };
    let mut ui = full_starred_simulator(state, size);
    let snapshot = ui.snapshot(&state.theme()).expect("real root frame");
    let name = format!("starred-{}x{}-{stage}", size.0, size.1);
    // The enclosing output directory is unique to this test run. This
    // creates evidence, not a baseline comparison with a manufactured pass.
    let found = || {
        std::fs::read_dir(output)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().is_some_and(|ext| ext == "png")
                    && path
                        .file_stem()
                        .is_some_and(|stem| stem.to_string_lossy().starts_with(&name))
            })
            .collect::<Vec<_>>()
    };
    assert!(
        found().is_empty(),
        "never overwrite previous screenshot evidence"
    );
    assert!(
        snapshot
            .matches_image(output.join(&name))
            .expect("write fresh PNG")
    );
    let files = found();
    assert_eq!(files.len(), 1, "exactly one renderer capture per stage");
    assert_eq!(
        image::image_dimensions(&files[0]).expect("valid screenshot PNG"),
        (size.0 * 2, size.1 * 2), // iced_test's explicit two-times render scale
    );
    eprintln!("full demo Starred capture: {}", files[0].display());
}

fn full_seed_starred_flow(size: (u32, u32), theme: ThemeMode, output: Option<&std::path::Path>) {
    let mut s = test_support::demo_state_with(
        &format!("starred-full-{}-{}-{theme:?}", size.0, size.1),
        theme,
        true,
    );
    let _ = s.update(Message::Motion(motion::MotionAction::SetReduced(true)));
    let _ = s.update(Message::WindowResized(size.0 as f32, size.1 as f32));
    assert!(s.backend.is_none());
    assert_eq!(s.active_chat_id.as_ref(), Some(&ChatId::from(CHAT_MAYA)));
    let store = s
        .demo_store
        .as_ref()
        .expect("unmodified populated demo store");
    assert_eq!(store.messages_by_chat.len(), 14);
    assert_eq!(store.details_by_chat.len(), 14);
    let before_store = store.messages_by_chat.clone();
    let before_details = store.details_by_chat.clone();
    let before_chats = s.chats.clone();
    s.type_draft(DRAFT);
    s.composer.perform(text_editor::Action::SelectAll);

    actual_settings_starred_navigation(&mut s, size);
    let projected = s.starred_messages.clone();
    assert_eq!(projected.len(), 4, "all original seeded bookmarks present");
    let eligible: Vec<_> = projected
        .iter()
        .filter(|item| s.demo_offchat_open_action(item).is_some())
        .collect();
    assert_eq!(
        eligible.len(),
        3,
        "active chat's own bookmark is not an off-chat action"
    );
    let target = (*eligible[0]).clone();
    assert_ne!(target.chat_id, ChatId::from(CHAT_MAYA));
    let conversation = Conversation::snapshot(&s);
    let assert_unchanged = |s: &AppState| {
        let store = s.demo_store.as_ref().unwrap();
        assert_eq!(store.messages_by_chat, before_store);
        assert_eq!(store.details_by_chat, before_details);
        assert_eq!(s.starred_messages, projected);
        assert_eq!(s.chats, before_chats);
        conversation.assert_stayed(s);
        assert!(s.backend.is_none());
    };

    capture_full_starred_stage(&s, size, output, "before");
    full_open_and_check_controls(&mut s, size, &target);
    capture_full_starred_stage(&s, size, output, "confirm");
    let old_confirm = click_full_starred_action(&s, size, "Confirm unstar (demo)");
    let cancel = click_full_starred_action(&s, size, "Cancel unstar");
    let _ = s.update(cancel);
    assert!(s.demo_offchat_menu_actions(&target).is_none());
    assert_unchanged(&s);
    capture_full_starred_stage(&s, size, output, "cancelled");

    full_open_and_check_controls(&mut s, size, &target);
    full_starred_escape(&mut s, size);
    assert!(s.demo_offchat_menu_actions(&target).is_none());
    assert_unchanged(&s);
    capture_full_starred_stage(&s, size, output, "escaped");

    full_open_and_check_controls(&mut s, size, &target);
    let _ = s.update(old_confirm);
    assert!(s.demo_offchat_menu_actions(&target).is_some());
    assert_unchanged(&s);
    let confirm = click_full_starred_action(&s, size, "Confirm unstar (demo)");
    let _ = s.update(confirm.clone());
    let _ = s.update(confirm);
    let mut expected_store = before_store.clone();
    let expected_message = expected_store
        .get_mut(&target.chat_id)
        .unwrap()
        .iter_mut()
        .find(|message| message.id == target.message.id)
        .expect("exact source message");
    expected_message.is_starred = false;
    let mut expected_details = before_details.clone();
    expected_details
        .get_mut(&target.chat_id)
        .unwrap()
        .starred_count -= 1;
    let expected_projection: Vec<_> = projected
        .iter()
        .filter(|item| **item != target)
        .cloned()
        .collect();
    let store = s.demo_store.as_ref().unwrap();
    assert_eq!(store.messages_by_chat, expected_store);
    assert_eq!(store.details_by_chat, expected_details);
    assert_eq!(s.starred_messages, expected_projection);
    assert_eq!(s.starred_messages.len(), 3);
    assert_eq!(s.chats, before_chats);
    conversation.assert_stayed(&s);
    assert!(s.backend.is_none());
    capture_full_starred_stage(&s, size, output, "confirmed");
}

#[test]
fn actual_full_seed_starred_controls_fit_minimum_and_compact_boundary() {
    // 650 is the actual minimum window; 749 has the tightest sidebar
    // (compact three-column shell), which is the more severe horizontal case.
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        for size in [(650, 550), (749, 550), (900, 550)] {
            full_seed_starred_flow(size, theme, None);
        }
    }
}

#[test]
#[ignore = "writes fresh full-seed Starred visual evidence to $WA_PARITY_DIR"]
fn capture_full_seed_starred_min_width() {
    let Some(dir) = std::env::var_os("WA_PARITY_DIR") else {
        panic!("set WA_PARITY_DIR to a disposable output directory");
    };
    let output = PathBuf::from(dir).join(format!(
        "starred-full-seed-{}-{}",
        std::process::id(),
        wacore::time::now_millis(),
    ));
    assert!(!output.exists());
    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let theme_output = output.join(format!("{theme:?}"));
        std::fs::create_dir_all(&theme_output).expect("fresh theme output directory");
        for size in [(650, 550), (749, 550), (900, 550)] {
            full_seed_starred_flow(size, theme, Some(&theme_output));
        }
    }
}

// Stage A only: compile after the guarded demo QR (#275) is integrated on
// the #281 branch, preserving both post-update reconciliation hooks.
#[test]
fn demo_starred_route_retires_group_qr_and_unstar_without_selecting_the_other_chat() {
    use crate::model::RightDrawerMode;
    use crate::state::demo_seed::CHAT_RUST_CORE;
    use crate::state::groups::GroupAction;
    use iced_test::selector::{Candidate, Target};

    let mut s = test_support::demo_state_with("combined-starred-group-qr", ThemeMode::Dark, false);
    s.motion.apply(motion::MotionAction::SetReduced(true));
    let group = ChatId::from(CHAT_RUST_CORE);
    let maya = ChatId::from(CHAT_MAYA);
    // Wide layout keeps the retained invite drawer as a pushing pane; the
    // medium overlay scrim would otherwise intercept a real Starred click.
    let _ = s.update(Message::WindowResized(1440.0, 900.0));
    let _ = s.update(Message::SelectChat(group.clone()));
    let _ = s.update(Message::ToggleRightDrawer(RightDrawerMode::ChatInfo));
    let _ = s.update(Message::Groups(GroupAction::OpenInvite));
    let expected = s.active_invite_link().cloned().expect("fictional link");
    s.type_draft("retain group composer");
    let transcript = s.messages.clone();
    let unread = s.total_unread;
    let pending_reads = s.pending_reads.clone();
    let before_store = s.demo_store.as_ref().unwrap().messages_by_chat.clone();
    let before_details = s.demo_store.as_ref().unwrap().details_by_chat.clone();

    let capture = |state: &AppState, label: &str| {
        let mut ui = Simulator::with_size(iced::Settings::default(), (1440.0, 900.0), root(state));
        ui.click(label).expect("actual visible cross-flow widget");
        let actions: Vec<_> = ui.into_messages().collect();
        assert_eq!(actions.len(), 1);
        actions.into_iter().next().unwrap()
    };
    let qr_click = |state: &AppState, visible: bool| {
        let (current, _) = state.demo_invite_qr_view().expect("eligible QR scope");
        let action = capture(
            state,
            if visible {
                "Show demo QR code"
            } else {
                "Hide demo QR code"
            },
        );
        assert!(
            matches!(&action, Message::Groups(GroupAction::SetDemoInviteQr { ticket, visible: target })
                if Arc::ptr_eq(ticket, current) && *target == visible),
            "actual QR widget emitted exact current ticket and direction"
        );
        action
    };
    let target = |state: &AppState| {
        let mut candidates = state
            .starred_messages
            .iter()
            .filter(|item| item.chat_id == maya && item.message.id.as_ref() == "my-2");
        let item = candidates
            .next()
            .expect("seeded exact Maya bookmark")
            .clone();
        assert!(candidates.next().is_none());
        item
    };
    // Several real rows share "Unstar (demo)". Count only eligible physical
    // rows in their rendered order and click the corresponding *raw text*
    // candidate, not the first text match or a directly minted reducer action.
    let open_maya = |state: &AppState, item: &StarredMessageItem| {
        let index = state
            .starred_messages
            .iter()
            .filter(|r| state.demo_offchat_open_action(r).is_some())
            .position(|r| r == item)
            .expect("exact off-chat Maya row currently offered");
        let mut seen = 0;
        let selector = move |candidate: Candidate<'_>| {
            if matches!(&candidate, Candidate::Text { content, .. } if *content == "Unstar (demo)")
            {
                let current = seen;
                seen += 1;
                (current == index).then(|| Target::from(candidate))
            } else {
                None
            }
        };
        let mut ui = Simulator::with_size(iced::Settings::default(), (1440.0, 900.0), root(state));
        ui.click(selector)
            .expect("actual exact off-chat disclosure button");
        let actions: Vec<_> = ui.into_messages().collect();
        assert!(matches!(
            actions.as_slice(),
            [Message::DemoOffChatUnstar(_)]
        ));
        actions.into_iter().next().unwrap()
    };
    let menu_click = |state: &AppState, label: &str| {
        let action = capture(state, label);
        assert!(matches!(&action, Message::DemoOffChatUnstar(_)));
        action
    };

    let show = qr_click(&s, true);
    let _ = s.update(show);
    assert_eq!(s.demo_invite_qr_view().unwrap().1, Some(expected.as_ref()));
    let hide = qr_click(&s, false);
    let _ = s.update(hide.clone());
    let old_show = qr_click(&s, true);

    // Deliberate application-level route change while the invite drawer
    // remains retained; #275 and #281 are mutually exclusive visual scopes.
    let _ = s.update(Message::SelectNavTab(NavTab::Starred));
    assert!(s.demo_invite_qr_view().is_none());
    let source = target(&s);
    let before = before_details[&maya].starred_count;
    assert!(before > 0);
    let stale_open = open_maya(&s, &source);
    let _ = s.update(stale_open.clone());
    assert!(s.demo_offchat_menu_actions(&source).is_some());
    let old_cancel = menu_click(&s, "Cancel unstar");
    let old_confirm = menu_click(&s, "Confirm unstar (demo)");
    let _ = s.update(old_show.clone());
    assert!(s.demo_invite_qr_view().is_none());
    assert!(s.demo_offchat_menu_actions(&source).is_some());

    let _ = s.update(Message::SelectNavTab(NavTab::Chats));
    assert_eq!(s.right_drawer, RightDrawerMode::GroupInvite);
    assert!(s.demo_invite_qr_view().unwrap().1.is_none());
    for action in [
        old_confirm.clone(),
        old_cancel.clone(),
        old_show,
        stale_open.clone(),
    ] {
        let _ = s.update(action);
    }
    assert!(s.demo_invite_qr_view().unwrap().1.is_none());
    assert_eq!(
        s.demo_store.as_ref().unwrap().messages_by_chat,
        before_store
    );
    let fresh_show = qr_click(&s, true);
    let _ = s.update(fresh_show);
    let _ = s.update(hide);
    assert_eq!(s.demo_invite_qr_view().unwrap().1, Some(expected.as_ref()));

    let _ = s.update(Message::SelectNavTab(NavTab::Starred));
    let item = target(&s);
    assert_eq!(item.message, source.message);
    assert_eq!(
        s.demo_store.as_ref().unwrap().details_by_chat[&maya].starred_count,
        before
    );
    let _ = s.update(stale_open);
    assert!(s.demo_offchat_menu_actions(&item).is_none());
    let valid_open = open_maya(&s, &item);
    let _ = s.update(valid_open);
    let _ = s.update(old_confirm);
    let _ = s.update(old_cancel);
    assert!(
        s.demo_offchat_menu_actions(&item).is_some(),
        "new disclosure survived stale actions"
    );
    assert_eq!(
        s.demo_store.as_ref().unwrap().messages_by_chat,
        before_store
    );
    let fresh_confirm = menu_click(&s, "Confirm unstar (demo)");
    let _ = s.update(fresh_confirm.clone());
    let _ = s.update(fresh_confirm);

    let mut expected_store = before_store;
    let message = expected_store
        .get_mut(&maya)
        .unwrap()
        .iter_mut()
        .find(|row| row.id.as_ref() == "my-2")
        .expect("removing a bookmark does not delete its original message");
    message.is_starred = false;
    let mut expected_details = before_details;
    expected_details.get_mut(&maya).unwrap().starred_count -= 1;
    let store = s.demo_store.as_ref().unwrap();
    assert_eq!(store.messages_by_chat, expected_store);
    assert_eq!(store.details_by_chat, expected_details);
    assert_eq!(store.details_by_chat[&maya].starred_count, before - 1);
    assert!(
        !s.starred_messages
            .iter()
            .any(|r| r.chat_id == maya && r.message.id.as_ref() == "my-2")
    );
    assert_eq!(s.active_chat_id, Some(group));
    assert_eq!(s.messages, transcript);
    assert_eq!(s.total_unread, unread);
    assert_eq!(s.pending_reads, pending_reads);
    assert_eq!(s.composer.text(), "retain group composer");
    assert!(s.backend.is_none());
}
