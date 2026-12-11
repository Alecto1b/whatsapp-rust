use super::preferences::NotificationPrefs;
use super::summarize_message_content;
#[cfg(test)]
use crate::backend::notifier::Notifier;
use crate::model::{ChatId, ChatSummary, MessageContent, UiMessage};
use iced::Task;
use std::hash::{Hash, Hasher};
#[cfg(test)]
use std::sync::Arc;

const GENERIC_BODY: &str = "New message";
const LOCKED_TITLE: &str = "WhatsApp";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationRequest {
    pub chat_id: ChatId,
    pub title: String,
    pub body: String,
    pub play_sound: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusContext {
    pub window_focused: bool,
    pub active_chat: Option<ChatId>,
}

pub fn notification_for(
    msg: &UiMessage,
    chat: &ChatSummary,
    prefs: NotificationPrefs,
    view: FocusContext,
) -> Option<NotificationRequest> {
    if msg.from_me
        || matches!(msg.content, MessageContent::System(_))
        || chat.id.as_str().ends_with("@newsletter")
    {
        return None;
    }
    if chat.is_muted_at(wacore::time::now_secs()) {
        return None;
    }
    let enabled = if chat.is_group {
        prefs.groups
    } else {
        prefs.messages
    };
    if !enabled {
        return None;
    }
    if view.window_focused && view.active_chat.as_ref() == Some(&chat.id) {
        return None;
    }

    let (title, body) = if chat.is_locked {
        let body = match chat.unread_count {
            0 | 1 => "1 new message".to_string(),
            count => format!("{count} new messages"),
        };
        (LOCKED_TITLE.to_string(), body)
    } else {
        let text = if prefs.show_previews {
            summarize_message_content(&msg.content).0
        } else {
            GENERIC_BODY.to_string()
        };
        let body = if chat.is_group {
            format!("{}: {text}", msg.sender_name)
        } else {
            text
        };
        (chat.title.to_string(), body)
    };
    Some(NotificationRequest {
        chat_id: chat.id.clone(),
        title,
        body,
        play_sound: prefs.sounds,
    })
}

pub(super) struct NotificationClicks(pub(super) async_channel::Receiver<ChatId>);

impl Hash for NotificationClicks {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "notification-clicks".hash(state);
    }
}

pub(super) fn notification_click_stream(
    feed: &NotificationClicks,
) -> impl futures::Stream<Item = super::Message> + Send + use<> {
    futures::stream::unfold(feed.0.clone(), |rx| async move {
        let chat_id = rx.recv().await.ok()?;
        Some((super::Message::NotificationClicked(chat_id), rx))
    })
}

impl super::AppState {
    #[cfg(test)]
    pub fn set_notifier(&mut self, notifier: Arc<dyn Notifier>) {
        self.notifier = notifier;
    }

    pub(super) fn handle_window_focus(&mut self, focused: bool) {
        self.window_focused = focused;
        if !focused {
            self.keep_draft();
        }
        if focused && let Some(chat_id) = &self.active_chat_id {
            self.notifier.close_chat(chat_id);
            self.flush_pending_reads();
        }
    }

    pub(super) fn notify_incoming(&mut self, msg: &UiMessage) {
        let Some(chat) = self
            .chats
            .iter()
            .chain(self.chat_lock.chats())
            .find(|c| c.id == msg.chat_id)
        else {
            return;
        };
        let view = FocusContext {
            window_focused: self.window_focused,
            active_chat: self.active_chat_id.clone(),
        };
        // Any chat could be a locked one until the locks are known.
        let withheld = self.chats_withheld().then(|| ChatSummary {
            is_locked: true,
            ..chat.clone()
        });
        let chat = withheld.as_ref().unwrap_or(chat);
        if let Some(request) = notification_for(msg, chat, self.account.notifications, view) {
            if !chat.is_locked {
                self.alerted_chats.insert(chat.id.clone(), chat.clone());
            }
            self.notifier.show(request);
        }
    }

    pub(super) fn handle_notification_click(&mut self, chat_id: ChatId) -> Task<super::Message> {
        if self.chats_withheld() {
            return self.show_window();
        }
        if self.chat_lock.seals(&chat_id) {
            let prompt = self.ask_secret_code(Some(chat_id));
            return Task::batch([prompt, self.show_window()]);
        }
        if !self.chat_lock.holds(&chat_id)
            && self.chats.iter().all(|c| c.id != chat_id)
            && let Some(chat) = self.alerted_chats.get(&chat_id)
        {
            self.chats.push(chat.clone());
            super::sort_chats(&mut self.chats);
        }
        let tab = self.nav_tab;
        self.handle_select_chat(chat_id);
        if self.nav_tab != tab {
            self.request_live_chats();
        }
        Task::batch([
            iced::widget::operation::focus(super::COMPOSER_ID),
            self.show_window(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BackendEvent, ThemeMode};
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN, CHAT_RUST_CORE};
    use crate::state::{AppState, Message};
    use crate::views::test_support::demo_state_with;
    use std::sync::Mutex;

    const FAR_FUTURE_SECS: i64 = 4_102_444_800;

    fn chat(id: &str, is_group: bool) -> ChatSummary {
        let title = if is_group { "Rust Core" } else { "Maya Chen" };
        ChatSummary {
            is_group,
            ..crate::views::test_chat(id, title)
        }
    }

    fn incoming(chat: &ChatSummary, text: &str) -> UiMessage {
        UiMessage {
            id: "3EB0A1".into(),
            chat_id: chat.id.clone(),
            sender_jid: "15550100001@s.whatsapp.net".into(),
            sender_name: "Maya".into(),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_700_000_000,
            content: MessageContent::Text(text.to_string()),
            receipt: crate::model::ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        }
    }

    fn away() -> FocusContext {
        FocusContext {
            window_focused: true,
            active_chat: None,
        }
    }

    fn decide(chat: &ChatSummary, msg: &UiMessage) -> Option<NotificationRequest> {
        notification_for(msg, chat, NotificationPrefs::default(), away())
    }

    #[test]
    fn an_incoming_message_notifies_with_the_chat_title_and_its_text() {
        let chat = chat(CHAT_MAYA, false);
        let request = decide(&chat, &incoming(&chat, "Lunch at noon?")).expect("notification");

        assert_eq!(
            request,
            NotificationRequest {
                chat_id: chat.id.clone(),
                title: "Maya Chen".to_string(),
                body: "Lunch at noon?".to_string(),
                play_sound: true,
            }
        );
    }

    #[test]
    fn own_messages_never_notify() {
        let chat = chat(CHAT_MAYA, false);
        let mut msg = incoming(&chat, "sent from my phone");
        msg.from_me = true;

        assert_eq!(decide(&chat, &msg), None);
    }

    #[test]
    fn a_chat_muted_forever_stays_silent() {
        let mut chat = chat(CHAT_MAYA, false);
        chat.is_muted = true;

        assert_eq!(decide(&chat, &incoming(&chat, "hi")), None);
    }

    #[test]
    fn a_chat_muted_until_a_future_time_stays_silent_in_either_unit() {
        let mut chat = chat(CHAT_MAYA, false);
        chat.is_muted = true;
        for until in [FAR_FUTURE_SECS, FAR_FUTURE_SECS * 1000] {
            chat.mute_until_ts = Some(until);
            assert_eq!(decide(&chat, &incoming(&chat, "hi")), None, "{until}");
        }
    }

    #[test]
    fn an_expired_mute_notifies_again_in_either_unit() {
        let mut chat = chat(CHAT_MAYA, false);
        chat.is_muted = true;
        for until in [1_600_000_000, 1_600_000_000_000] {
            chat.mute_until_ts = Some(until);
            assert!(decide(&chat, &incoming(&chat, "hi")).is_some(), "{until}");
        }
    }

    #[test]
    fn groups_off_silences_groups_but_not_direct_chats() {
        let prefs = NotificationPrefs {
            groups: false,
            ..NotificationPrefs::default()
        };
        let group = chat(CHAT_RUST_CORE, true);
        let direct = chat(CHAT_MAYA, false);

        assert_eq!(
            notification_for(&incoming(&group, "hi"), &group, prefs, away()),
            None
        );
        assert!(notification_for(&incoming(&direct, "hi"), &direct, prefs, away()).is_some());
    }

    #[test]
    fn messages_off_silences_direct_chats_but_not_groups() {
        let prefs = NotificationPrefs {
            messages: false,
            ..NotificationPrefs::default()
        };
        let group = chat(CHAT_RUST_CORE, true);
        let direct = chat(CHAT_MAYA, false);

        assert_eq!(
            notification_for(&incoming(&direct, "hi"), &direct, prefs, away()),
            None
        );
        assert!(notification_for(&incoming(&group, "hi"), &group, prefs, away()).is_some());
    }

    #[test]
    fn the_open_chat_stays_silent_only_while_the_window_is_focused() {
        let chat = chat(CHAT_MAYA, false);
        let msg = incoming(&chat, "hi");
        let open_chat = |window_focused| FocusContext {
            window_focused,
            active_chat: Some(chat.id.clone()),
        };

        assert_eq!(
            notification_for(&msg, &chat, NotificationPrefs::default(), open_chat(true)),
            None
        );
        assert!(
            notification_for(&msg, &chat, NotificationPrefs::default(), open_chat(false)).is_some()
        );
    }

    #[test]
    fn another_chat_notifies_even_while_the_window_is_focused() {
        let chat = chat(CHAT_MAYA, false);
        let view = FocusContext {
            window_focused: true,
            active_chat: Some(ChatId::from(CHAT_RUST_CORE)),
        };

        assert!(
            notification_for(
                &incoming(&chat, "hi"),
                &chat,
                NotificationPrefs::default(),
                view
            )
            .is_some()
        );
    }

    #[test]
    fn previews_off_replaces_the_text_with_a_generic_body() {
        let chat = chat(CHAT_MAYA, false);
        let prefs = NotificationPrefs {
            show_previews: false,
            ..NotificationPrefs::default()
        };

        let request =
            notification_for(&incoming(&chat, "secret plans"), &chat, prefs, away()).expect("some");

        assert_eq!(request.body, "New message");
    }

    #[test]
    fn a_group_body_starts_with_the_sender_name() {
        let chat = chat(CHAT_RUST_CORE, true);

        let request = decide(&chat, &incoming(&chat, "release is out")).expect("notification");

        assert_eq!(request.title, "Rust Core");
        assert_eq!(request.body, "Maya: release is out");
    }

    #[test]
    fn sounds_off_asks_for_a_silent_notification() {
        let chat = chat(CHAT_MAYA, false);
        let prefs = NotificationPrefs {
            sounds: false,
            ..NotificationPrefs::default()
        };

        let request = notification_for(&incoming(&chat, "hi"), &chat, prefs, away()).expect("some");

        assert!(!request.play_sound);
    }

    #[test]
    fn an_always_muted_chat_from_history_sync_stays_silent() {
        let mut chat = chat(CHAT_MAYA, false);
        chat.is_muted = true;
        chat.mute_until_ts = Some(-1);

        assert_eq!(decide(&chat, &incoming(&chat, "hi")), None);
    }

    #[test]
    fn a_locked_chat_notifies_without_naming_the_chat_or_quoting_it() {
        let mut chat = chat(CHAT_RUST_CORE, true);
        chat.is_locked = true;

        let request = decide(&chat, &incoming(&chat, "the secret")).expect("notification");

        assert_eq!(request.title, "WhatsApp");
        assert_eq!(request.body, "1 new message");

        chat.unread_count = 3;
        let request = decide(&chat, &incoming(&chat, "another")).expect("notification");

        assert_eq!(request.body, "3 new messages");
    }

    #[test]
    fn channel_posts_never_notify() {
        let chat = chat("120363000000000009@newsletter", false);

        assert_eq!(decide(&chat, &incoming(&chat, "daily digest")), None);
    }

    #[test]
    fn system_notices_never_notify() {
        let chat = chat(CHAT_RUST_CORE, true);
        let mut msg = incoming(&chat, "");
        msg.content = MessageContent::System("Maya added Owen".to_string());

        assert_eq!(decide(&chat, &msg), None);
    }

    #[derive(Default)]
    struct RecordingNotifier {
        shown: Mutex<Vec<NotificationRequest>>,
        closed: Mutex<Vec<ChatId>>,
    }

    impl RecordingNotifier {
        fn shown(&self) -> Vec<NotificationRequest> {
            self.shown.lock().expect("shown").clone()
        }

        fn closed(&self) -> Vec<ChatId> {
            self.closed.lock().expect("closed").clone()
        }
    }

    impl Notifier for RecordingNotifier {
        fn show(&self, request: NotificationRequest) {
            self.shown.lock().expect("shown").push(request);
        }

        fn close_chat(&self, chat_id: &ChatId) {
            self.closed.lock().expect("closed").push(chat_id.clone());
        }

        fn clicks(&self) -> async_channel::Receiver<ChatId> {
            async_channel::bounded(1).1
        }
    }

    fn watched_state(label: &str) -> (AppState, Arc<RecordingNotifier>) {
        let mut state = demo_state_with(label, ThemeMode::Dark, true);
        let notifier = Arc::new(RecordingNotifier::default());
        state.set_notifier(notifier.clone());
        (state, notifier)
    }

    fn live_message(state: &AppState, chat_id: &str, text: &str) -> BackendEvent {
        let chat = state
            .chats
            .iter()
            .find(|c| c.id.as_str() == chat_id)
            .expect("demo chat");
        BackendEvent::LiveMessageReceived {
            message: Box::new(incoming(chat, text)),
            mentions_me: false,
        }
    }

    fn receive(state: &mut AppState, event: BackendEvent) {
        let _ = state.update(Message::BackendEvent(Box::new(event)));
    }

    #[test]
    fn a_live_message_in_another_chat_shows_a_notification() {
        let (mut state, notifier) = watched_state("notify_other_chat");
        let event = live_message(&state, CHAT_OWEN, "are you coming?");

        receive(&mut state, event);

        let shown = notifier.shown();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].chat_id, ChatId::from(CHAT_OWEN));
        assert_eq!(shown[0].body, "are you coming?");
    }

    #[test]
    fn a_live_message_in_the_open_chat_is_silent_until_the_window_loses_focus() {
        let (mut state, notifier) = watched_state("notify_open_chat");
        let event = live_message(&state, CHAT_MAYA, "hello");

        receive(&mut state, event.clone());
        assert!(notifier.shown().is_empty());

        let _ = state.update(Message::WindowFocusChanged(false));
        receive(&mut state, event);
        assert_eq!(notifier.shown().len(), 1);
    }

    #[test]
    fn the_notification_settings_decide_whether_a_live_message_notifies() {
        let (mut state, notifier) = watched_state("notify_settings");
        let event = live_message(&state, CHAT_OWEN, "hi");
        receive(&mut state, event.clone());
        assert_eq!(notifier.shown().len(), 1);

        state.account.notifications.messages = false;
        receive(&mut state, event);

        assert_eq!(notifier.shown().len(), 1);
    }

    #[test]
    fn stored_messages_never_notify() {
        let (mut state, notifier) = watched_state("notify_stored");
        let BackendEvent::LiveMessageReceived { message, .. } =
            live_message(&state, CHAT_OWEN, "old")
        else {
            unreachable!()
        };

        receive(&mut state, BackendEvent::MessageUpserted(message));

        assert!(notifier.shown().is_empty());
    }

    #[test]
    fn opening_a_chat_closes_its_notifications() {
        let (mut state, notifier) = watched_state("notify_open_closes");

        let _ = state.update(Message::SelectChat(ChatId::from(CHAT_OWEN)));

        assert_eq!(notifier.closed(), vec![ChatId::from(CHAT_OWEN)]);
    }

    #[test]
    fn focusing_the_window_closes_the_notifications_of_the_open_chat() {
        let (mut state, notifier) = watched_state("notify_focus_closes");
        let _ = state.update(Message::WindowFocusChanged(false));
        assert!(notifier.closed().is_empty());

        let _ = state.update(Message::WindowFocusChanged(true));

        assert_eq!(notifier.closed(), vec![ChatId::from(CHAT_MAYA)]);
    }

    fn lock(state: &mut AppState, chat_id: &str) {
        let chat = state
            .chats
            .iter()
            .find(|c| c.id.as_str() == chat_id)
            .expect("demo chat");
        let snapshot = crate::backend::chat_lock::ChatLockSnapshot {
            check: crate::backend::chat_lock::LockCheck::Verified,
            chats: vec![ChatSummary {
                is_locked: true,
                ..chat.clone()
            }],
            jids: [chat.id.clone()].into(),
            settings: Default::default(),
        };
        receive(state, BackendEvent::ChatLockChanged(Box::new(snapshot)));
    }

    #[test]
    fn a_live_message_in_a_locked_chat_notifies_without_its_name_or_text() {
        let (mut state, notifier) = watched_state("notify_locked");
        let event = live_message(&state, CHAT_OWEN, "the secret");
        lock(&mut state, CHAT_OWEN);

        receive(&mut state, event);

        let shown = notifier.shown();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].title, "WhatsApp");
        assert!(!shown[0].body.contains("secret"), "{}", shown[0].body);
    }

    #[test]
    fn locking_a_chat_withdraws_its_notification_and_a_late_click_asks_for_the_code() {
        let (mut state, notifier) = watched_state("notify_then_lock");
        let event = live_message(&state, CHAT_OWEN, "are you coming?");
        receive(&mut state, event);

        lock(&mut state, CHAT_OWEN);
        assert!(notifier.closed().contains(&ChatId::from(CHAT_OWEN)));
        let _ = state.update(Message::NotificationClicked(ChatId::from(CHAT_OWEN)));

        assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));
        assert!(state.chats.iter().all(|c| c.id.as_str() != CHAT_OWEN));
        assert!(state.chat_lock.prompt.is_some());
    }

    #[test]
    fn a_message_arriving_before_the_account_locks_are_known_names_nobody() {
        let (mut state, notifier) = watched_state("notify_before_locks");
        let event = live_message(&state, CHAT_OWEN, "the secret");
        state.config.demo_mode = crate::model::DemoMode::Live;
        state.chat_lock = Default::default();

        receive(&mut state, event);

        let shown: Vec<_> = notifier
            .shown()
            .into_iter()
            .map(|request| (request.title, request.body))
            .collect();
        assert_eq!(
            shown,
            [("WhatsApp".to_string(), "1 new message".to_string())]
        );
    }

    fn list_without(state: &mut AppState, hidden: &str) {
        let chats = state
            .chats
            .iter()
            .filter(|c| c.id.as_str() != hidden)
            .cloned()
            .collect();
        receive(
            state,
            BackendEvent::ChatsLoaded {
                chats,
                archived_count: 0,
                total_unread: 0,
            },
        );
    }

    #[test]
    fn clicking_a_notification_shows_a_chat_the_current_list_filtered_out() {
        let (mut state, _notifier) = watched_state("notify_click_filtered");
        let event = live_message(&state, CHAT_OWEN, "ping");
        receive(&mut state, event);
        list_without(&mut state, CHAT_OWEN);

        let _ = state.update(Message::NotificationClicked(ChatId::from(CHAT_OWEN)));

        let shown = state.active_chat().map(|c| c.id.clone());
        assert_eq!(shown, Some(ChatId::from(CHAT_OWEN)));
    }

    #[test]
    fn the_open_chat_stays_on_screen_when_the_list_is_filtered_without_it() {
        let (mut state, _notifier) = watched_state("open_chat_filtered");

        list_without(&mut state, CHAT_MAYA);

        let shown = state.active_chat().map(|c| c.id.clone());
        assert_eq!(shown, Some(ChatId::from(CHAT_MAYA)));
    }

    #[test]
    fn clicking_a_notification_opens_its_chat() {
        let (mut state, notifier) = watched_state("notify_click");
        assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_MAYA)));

        let _ = state.update(Message::NotificationClicked(ChatId::from(CHAT_OWEN)));

        assert_eq!(state.active_chat_id, Some(ChatId::from(CHAT_OWEN)));
        assert_eq!(notifier.closed(), vec![ChatId::from(CHAT_OWEN)]);
    }
}
