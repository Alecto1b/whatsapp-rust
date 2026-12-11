use super::unread_divider::UnreadDivider;
use super::{AppState, Message, TIMELINE_ID};
use crate::model::{BackendCommand, ChatId};
use crate::views::conversation::JUMP_TO_BOTTOM_THRESHOLD;
use iced::Task;
use std::sync::Arc;

/// A read receipt tells the sender their message was seen, so it only goes
/// out while the window has focus and the newest messages are on screen.
pub(crate) fn can_mark_read(window_focused: bool, scrolled_from_bottom: f32) -> bool {
    window_focused && scrolled_from_bottom <= JUMP_TO_BOTTOM_THRESHOLD
}

/// Incoming ids of one chat that wait to be reported read, and the ids that
/// already were, so each message is reported once per open chat.
/// `unread_on_open` is how many messages were unread when the chat opened,
/// so its first page reports only those. `mentioned` are the held ids that
/// mention the user.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PendingReads {
    chat_id: Option<ChatId>,
    held: Vec<Arc<str>>,
    mentioned: Vec<Arc<str>>,
    reported: Vec<Arc<str>>,
    unread_on_open: u32,
}

impl PendingReads {
    fn for_chat(&self, chat_id: &ChatId) -> Self {
        if self.chat_id.as_ref() == Some(chat_id) {
            self.clone()
        } else {
            Self {
                chat_id: Some(chat_id.clone()),
                ..Self::default()
            }
        }
    }

    fn opened(&self, chat_id: &ChatId, unread: u32) -> Self {
        Self {
            unread_on_open: unread,
            ..self.for_chat(chat_id)
        }
    }

    fn is_known(&self, id: &Arc<str>) -> bool {
        self.held.contains(id) || self.reported.contains(id)
    }

    fn holds(&self, chat_id: &ChatId, id: &Arc<str>) -> bool {
        self.chat_id.as_ref() == Some(chat_id) && self.held.contains(id)
    }

    pub(crate) fn hold(&self, chat_id: &ChatId, ids: &[Arc<str>]) -> Self {
        let base = self.for_chat(chat_id);
        let fresh = ids.iter().filter(|id| !base.is_known(id)).cloned();
        Self {
            held: base.held.iter().cloned().chain(fresh).collect(),
            ..base
        }
    }

    /// Returns the state after reporting, and the ids to report now:
    /// everything held plus `ids`, minus what was already reported.
    pub(crate) fn report(&self, chat_id: &ChatId, ids: &[Arc<str>]) -> (Self, Vec<Arc<str>>) {
        let base = self.hold(chat_id, ids);
        let due = base.held.clone();
        let next = Self {
            reported: base
                .reported
                .iter()
                .cloned()
                .chain(due.iter().cloned())
                .collect(),
            held: Vec::new(),
            mentioned: Vec::new(),
            chat_id: base.chat_id,
            unread_on_open: base.unread_on_open,
        };
        (next, due)
    }

    /// Drops what waits on messages that are gone.
    pub(crate) fn retaining(&self, kept: impl Fn(&Arc<str>) -> bool) -> Self {
        let only = |ids: &[Arc<str>]| ids.iter().filter(|id| kept(id)).cloned().collect();
        Self {
            held: only(&self.held),
            mentioned: only(&self.mentioned),
            unread_on_open: 0,
            ..self.clone()
        }
    }

    fn with_mention(&self, chat_id: &ChatId, id: &Arc<str>) -> Self {
        if !self.holds(chat_id, id) || self.mentioned.contains(id) {
            return self.clone();
        }
        Self {
            mentioned: self.mentioned.iter().chain([id]).cloned().collect(),
            ..self.clone()
        }
    }
}

/// What the jump-to-bottom button shows about the messages below the view:
/// how many arrived unseen and whether one of them mentions the user.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct JumpBadge {
    pub unseen: usize,
    pub mentioned: bool,
}

impl AppState {
    pub fn jump_badge(&self) -> JumpBadge {
        if self.pending_reads.chat_id != self.active_chat_id {
            return JumpBadge::default();
        }
        JumpBadge {
            unseen: self.pending_reads.held.len(),
            mentioned: !self.pending_reads.mentioned.is_empty(),
        }
    }

    pub(super) fn note_held_mention(&mut self, chat_id: &ChatId, id: &Arc<str>) {
        self.pending_reads = self.pending_reads.with_mention(chat_id, id);
    }

    fn may_mark_read(&self) -> bool {
        !self.has_newer_local_messages
            && !self.jump_in_progress()
            && can_mark_read(self.window_focused, self.scrolled_from_bottom)
    }

    /// Reports `id` read if the user can see it. Returns whether it was newly
    /// held instead, so the chat counts it as unread until it comes into view.
    pub(super) fn hold_unseen(&mut self, chat_id: &ChatId, id: &Arc<str>) -> bool {
        let known =
            self.pending_reads.is_known(id) && self.pending_reads.chat_id.as_ref() == Some(chat_id);
        self.request_mark_read(chat_id.clone(), std::slice::from_ref(id));
        !known && self.pending_reads.holds(chat_id, id)
    }

    pub(super) fn request_mark_read(&mut self, chat_id: ChatId, ids: &[Arc<str>]) {
        if !self.may_mark_read() {
            self.pending_reads = self.pending_reads.hold(&chat_id, ids);
            return;
        }
        let (next, due) = self.pending_reads.report(&chat_id, ids);
        self.pending_reads = next;
        if due.is_empty() {
            return;
        }
        if let Some(chat) = self.chats.iter_mut().find(|chat| chat.id == chat_id)
            && chat.unread_count > 0
        {
            chat.unread_count = 0;
            self.recompute_chat_counters();
        }
        self.send_backend(BackendCommand::MarkChatRead {
            chat_id,
            message_ids: due,
        });
    }

    pub(super) fn note_chat_opened(&mut self, chat_id: &ChatId, unread: u32) {
        self.pending_reads = self.pending_reads.opened(chat_id, unread);
    }

    pub(super) fn report_unread_on_open(&mut self, chat_id: ChatId) {
        if self.pending_reads.chat_id.as_ref() != Some(&chat_id) {
            return;
        }
        let unread = std::mem::take(&mut self.pending_reads.unread_on_open);
        if unread == 0 {
            return;
        }
        let unread_ids: Vec<Arc<str>> = self
            .messages
            .iter()
            .filter(|m| !m.from_me)
            .rev()
            .take(unread as usize)
            .map(|m| Arc::clone(&m.id))
            .collect();
        self.unread_divider = UnreadDivider::above(&unread_ids, unread);
        self.request_mark_read(chat_id, &unread_ids);
    }

    pub(super) fn flush_pending_reads(&mut self) {
        if let Some(chat_id) = self.active_chat_id.clone() {
            self.request_mark_read(chat_id, &[]);
        }
    }

    /// Forgets the previous chat's held ids, which then stay unread, and
    /// brings the timeline widget back to the bottom so it agrees with
    /// `scrolled_from_bottom = 0`.
    pub(super) fn reset_timeline_for_new_chat(&mut self) {
        self.pending_reads = PendingReads::default();
        self.unread_divider = None;
        self.quote_jump = None;
        self.forget_timeline_rows();
        self.scrolled_from_bottom = 0.0;
        self.timeline_snap_pending = true;
    }

    pub(super) fn take_timeline_snap(&mut self) -> Option<Task<Message>> {
        std::mem::take(&mut self.timeline_snap_pending).then(|| {
            iced::widget::operation::snap_to(
                TIMELINE_ID,
                iced::widget::operation::RelativeOffset::START,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{
        AppConfig, BackendEvent, DemoMode, MessageContent, ReceiptStatus, ThemeMode, UiMessage,
    };
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use async_channel::Receiver;

    fn ids(raw: &[&str]) -> Vec<Arc<str>> {
        raw.iter().map(|id| Arc::from(*id)).collect()
    }

    fn live_state(label: &str) -> (AppState, Receiver<BackendCommand>) {
        let dir = temp_dir(label);
        let (mut state, _) = AppState::boot(AppConfig {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        });
        state.demo_store = None;
        let (backend, commands) =
            BackendHandle::with_command_receiver(&dir.join("backend")).expect("backend");
        state.backend = Some(backend);
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        drain(&commands);
        (state, commands)
    }

    fn drain(commands: &Receiver<BackendCommand>) -> Vec<BackendCommand> {
        std::iter::from_fn(|| commands.try_recv().ok()).collect()
    }

    fn read_ids(commands: &Receiver<BackendCommand>) -> Vec<Vec<Arc<str>>> {
        drain(commands)
            .into_iter()
            .filter_map(|command| match command {
                BackendCommand::MarkChatRead { message_ids, .. } if !message_ids.is_empty() => {
                    Some(message_ids)
                }
                _ => None,
            })
            .collect()
    }

    fn incoming(chat: &str, id: &str) -> UiMessage {
        UiMessage {
            id: Arc::from(id),
            chat_id: ChatId::from(chat),
            sender_jid: Arc::from("15550100001@s.whatsapp.net"),
            sender_name: Arc::from("Maya"),
            sender_color_idx: 1,
            from_me: false,
            timestamp: 4_000_000_000,
            content: MessageContent::Text("hi".into()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    fn upsert(chat: &str, id: &str) -> Message {
        Message::BackendEvent(Box::new(BackendEvent::MessageUpserted(Box::new(incoming(
            chat, id,
        )))))
    }

    fn page_loaded(chat: &str, messages: Vec<UiMessage>) -> Message {
        Message::BackendEvent(Box::new(BackendEvent::MessagesLoaded {
            chat_id: ChatId::from(chat),
            messages,
            has_more_local: false,
            before_ts: None,
        }))
    }

    #[test]
    fn only_a_focused_window_near_the_bottom_may_mark_read() {
        assert!(can_mark_read(true, 0.0));
        assert!(can_mark_read(true, 300.0));
        assert!(!can_mark_read(true, 300.5));
        assert!(!can_mark_read(false, 0.0));
    }

    #[test]
    fn held_ids_are_reported_once() {
        let chat = ChatId::from("15550100001@s.whatsapp.net");
        let held = PendingReads::default().hold(&chat, &ids(&["a", "b"]));
        let (after, due) = held.report(&chat, &ids(&["b", "c"]));
        assert_eq!(due, ids(&["a", "b", "c"]));

        let (_, again) = after.report(&chat, &ids(&["a", "c"]));
        assert!(again.is_empty());
    }

    #[test]
    fn holding_for_another_chat_drops_the_old_chats_ids() {
        let first = ChatId::from("15550100001@s.whatsapp.net");
        let second = ChatId::from("15550100002@s.whatsapp.net");
        let held = PendingReads::default()
            .hold(&first, &ids(&["a"]))
            .hold(&second, &ids(&["b"]));
        let (_, due) = held.report(&second, &[]);
        assert_eq!(due, ids(&["b"]));
    }

    #[test]
    fn incoming_message_while_unfocused_is_read_only_after_focus() {
        let (mut state, commands) = live_state("rr_unfocused");
        let _ = state.update(Message::WindowFocusChanged(false));
        let _ = state.update(upsert(CHAT_MAYA, "in-1"));
        assert!(read_ids(&commands).is_empty());

        let _ = state.update(Message::WindowFocusChanged(true));
        assert_eq!(read_ids(&commands), vec![ids(&["in-1"])]);
    }

    #[test]
    fn messages_waiting_to_be_seen_count_as_unread() {
        let (mut state, _commands) = live_state("rr_unread");
        let unread = |state: &AppState| {
            state
                .chats
                .iter()
                .find(|chat| chat.id.as_str() == CHAT_MAYA)
                .map(|chat| chat.unread_count)
        };
        let _ = state.update(Message::WindowFocusChanged(false));
        let _ = state.update(upsert(CHAT_MAYA, "in-1"));
        let _ = state.update(upsert(CHAT_MAYA, "in-1"));
        let _ = state.update(upsert(CHAT_MAYA, "in-2"));
        assert_eq!(unread(&state), Some(2));

        let _ = state.update(Message::WindowFocusChanged(true));
        assert_eq!(unread(&state), Some(0));
    }

    #[test]
    fn incoming_message_while_scrolled_up_is_read_when_back_at_bottom() {
        for back_down in [Message::TimelineScrolled(0.0), Message::JumpToBottom] {
            let (mut state, commands) = live_state("rr_scrolled");
            let _ = state.update(Message::TimelineScrolled(600.0));
            let _ = state.update(upsert(CHAT_MAYA, "in-1"));
            assert!(read_ids(&commands).is_empty());

            let _ = state.update(back_down);
            assert_eq!(read_ids(&commands), vec![ids(&["in-1"])]);
        }
    }

    #[test]
    fn incoming_message_at_bottom_and_focused_is_read_immediately() {
        let (mut state, commands) = live_state("rr_visible");
        let _ = state.update(upsert(CHAT_MAYA, "in-1"));
        assert_eq!(read_ids(&commands), vec![ids(&["in-1"])]);
    }

    #[test]
    fn held_reads_are_dropped_when_switching_chat() {
        let (mut state, commands) = live_state("rr_switch");
        let _ = state.update(Message::WindowFocusChanged(false));
        let _ = state.update(upsert(CHAT_MAYA, "maya-1"));
        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
        let _ = state.update(Message::WindowFocusChanged(true));
        let _ = state.update(Message::JumpToBottom);

        assert!(
            read_ids(&commands)
                .iter()
                .flatten()
                .all(|id| id.as_ref() != "maya-1")
        );
    }

    #[test]
    fn opening_a_chat_reports_only_the_messages_that_were_unread() {
        let (mut state, commands) = live_state("rr_open_unread");
        let page: Vec<UiMessage> = (1..=5)
            .map(|n| UiMessage {
                timestamp: 4_000_000_000 + n,
                ..incoming(CHAT_OWEN, &format!("o-{n}"))
            })
            .collect();
        let open_with = |state: &mut AppState, unread: u32| {
            if let Some(chat) = state.chats.iter_mut().find(|c| c.id.as_str() == CHAT_OWEN) {
                chat.unread_count = unread;
            }
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
            let _ = state.update(page_loaded(CHAT_OWEN, page.clone()));
        };

        open_with(&mut state, 2);
        assert_eq!(read_ids(&commands), vec![ids(&["o-5", "o-4"])]);

        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        open_with(&mut state, 0);
        let sent = drain(&commands);
        assert!(
            !sent
                .iter()
                .any(|c| matches!(c, BackendCommand::MarkChatRead { chat_id, .. } if chat_id.as_str() == CHAT_OWEN)),
            "{sent:?}"
        );
    }

    #[test]
    fn opening_a_chat_with_unread_marks_where_they_start_until_reopened_read() {
        let (mut state, _commands) = live_state("rr_divider");
        let page: Vec<UiMessage> = (1..=5)
            .map(|n| UiMessage {
                timestamp: 4_000_000_000 + n,
                ..incoming(CHAT_OWEN, &format!("o-{n}"))
            })
            .collect();
        let open_with = |state: &mut AppState, unread: u32| {
            if let Some(chat) = state.chats.iter_mut().find(|c| c.id.as_str() == CHAT_OWEN) {
                chat.unread_count = unread;
            }
            let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));
            let _ = state.update(page_loaded(CHAT_OWEN, page.clone()));
        };
        let divider = |state: &AppState| {
            state
                .unread_divider
                .as_ref()
                .map(|d| (d.first_unread.to_string(), d.label()))
        };

        open_with(&mut state, 2);
        let expected = Some(("o-4".to_owned(), "2 unread messages".to_owned()));
        assert_eq!(divider(&state), expected);

        let _ = state.update(upsert(CHAT_OWEN, "o-6"));
        let _ = state.update(page_loaded(CHAT_OWEN, page.clone()));
        assert_eq!(divider(&state), expected);

        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_MAYA)));
        open_with(&mut state, 0);
        assert_eq!(divider(&state), None);
    }

    #[test]
    fn messages_arriving_while_scrolled_up_count_on_the_jump_button_until_back_at_bottom() {
        let (mut state, _commands) = live_state("rr_badge");
        let live = |id: &str, mentions_me: bool| {
            Message::BackendEvent(Box::new(BackendEvent::LiveMessageReceived {
                message: Box::new(incoming(CHAT_MAYA, id)),
                mentions_me,
            }))
        };
        let _ = state.update(Message::TimelineScrolled(600.0));
        let _ = state.update(upsert(CHAT_MAYA, "in-1"));
        let _ = state.update(live("in-1", false));
        assert_eq!(
            state.jump_badge(),
            JumpBadge {
                unseen: 1,
                mentioned: false
            }
        );

        let _ = state.update(upsert(CHAT_MAYA, "in-2"));
        let _ = state.update(live("in-2", true));
        assert_eq!(
            state.jump_badge(),
            JumpBadge {
                unseen: 2,
                mentioned: true
            }
        );

        let _ = state.update(Message::TimelineScrolled(0.0));
        assert_eq!(state.jump_badge(), JumpBadge::default());
    }

    #[test]
    fn a_mention_seen_at_once_leaves_no_marker() {
        let (mut state, _commands) = live_state("rr_badge_seen");
        let _ = state.update(upsert(CHAT_MAYA, "in-1"));
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::LiveMessageReceived {
                message: Box::new(incoming(CHAT_MAYA, "in-1")),
                mentions_me: true,
            },
        )));
        let _ = state.update(Message::TimelineScrolled(600.0));
        assert_eq!(state.jump_badge(), JumpBadge::default());
    }

    #[test]
    fn page_load_while_unfocused_holds_reads() {
        let (mut state, commands) = live_state("rr_page");
        let _ = state.update(Message::WindowFocusChanged(false));
        let _ = state.update(page_loaded(CHAT_MAYA, vec![incoming(CHAT_MAYA, "p-1")]));
        assert!(read_ids(&commands).is_empty());

        let _ = state.update(Message::WindowFocusChanged(true));
        assert_eq!(read_ids(&commands), vec![ids(&["p-1"])]);
    }

    #[test]
    fn focus_after_notification_click_sends_each_id_once() {
        let (mut state, commands) = live_state("rr_notification");
        let _ = state.update(Message::WindowFocusChanged(false));
        let _ = state.update(upsert(CHAT_MAYA, "x"));
        let _ = state.update(Message::NotificationClicked(ChatId::from(CHAT_MAYA)));
        let _ = state.update(Message::WindowFocusChanged(true));
        let _ = state.update(page_loaded(CHAT_MAYA, vec![incoming(CHAT_MAYA, "x")]));

        let sent = read_ids(&commands);
        let times = sent
            .iter()
            .flatten()
            .filter(|id| id.as_ref() == "x")
            .count();
        assert_eq!(times, 1, "{sent:?}");
    }
}
