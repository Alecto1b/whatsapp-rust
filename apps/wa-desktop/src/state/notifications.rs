use super::calls::{CallInfo, CallState};
use super::preferences::NotificationPrefs;
use super::summarize_message_content;
#[cfg(test)]
use crate::backend::notifier::Notifier;
use crate::model::{ChatId, ChatSummary, MediaKind, MessageContent, ReactionAlert, UiMessage};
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
    if msg.from_me || matches!(msg.content, MessageContent::System(_)) {
        return None;
    }
    if !prefs.messages || stays_quiet(chat, &view) {
        return None;
    }

    let (title, body) = if chat.is_locked {
        (LOCKED_TITLE.to_string(), GENERIC_BODY.to_string())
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

/// A reaction to one of my messages, worded like WA Web's `getNotificationPartsForChatReaction`.
pub fn reaction_notification_for(
    reaction: &ReactionAlert,
    chat: &ChatSummary,
    prefs: NotificationPrefs,
    view: FocusContext,
) -> Option<NotificationRequest> {
    let target = &reaction.target;
    if !target.from_me || reaction.emoji.is_empty() {
        return None;
    }
    if !(prefs.messages && prefs.reactions) || stays_quiet(chat, &view) {
        return None;
    }
    if chat.is_locked {
        return Some(NotificationRequest {
            chat_id: chat.id.clone(),
            title: LOCKED_TITLE.to_string(),
            body: GENERIC_BODY.to_string(),
            play_sound: prefs.sounds,
        });
    }
    let reacted = if prefs.show_previews {
        Some(summarize_message_content(&target.content).0)
    } else {
        type_label(&target.content)
    }
    .map_or_else(|| "a message".to_string(), |body| format!("\"{body}\""));
    let action = format!("Reacted {} to {reacted}", reaction.emoji);
    let body = if chat.is_group {
        format!("{}: {action}", reaction.reactor)
    } else {
        action
    };
    Some(NotificationRequest {
        chat_id: chat.id.clone(),
        title: chat.title.to_string(),
        body,
        play_sound: prefs.sounds,
    })
}

/// What a reaction names its target as while previews are off. WA Web's
/// `getNotificationMessageBody` drops captions and file names then, and says "a message" for
/// text. It still quotes a poll's question; this names only its kind, so nothing typed leaks.
fn type_label(content: &MessageContent) -> Option<String> {
    let MessageContent::Media { attachment, .. } = content else {
        return matches!(content, MessageContent::Poll { .. }).then(|| "Poll".to_string());
    };
    let timed = |label: &str| match attachment.duration_secs {
        Some(secs) => format!("{label} ({}:{:02})", secs / 60, secs % 60),
        None => label.to_string(),
    };
    Some(match attachment.kind {
        MediaKind::Image => "Photo".to_string(),
        MediaKind::Video => timed("Video"),
        MediaKind::VoiceNote => timed("Voice message"),
        MediaKind::Audio => timed("Audio"),
        MediaKind::Document => "Document".to_string(),
        MediaKind::Sticker => "Sticker".to_string(),
    })
}

/// WA Web words a call alert this way in its closed-tab push content.
pub fn call_notification_for(
    info: &CallInfo,
    caller: &str,
    prefs: NotificationPrefs,
    window_focused: bool,
) -> Option<NotificationRequest> {
    if !prefs.calls || window_focused {
        return None;
    }
    let body = match (info.group, info.video) {
        (false, false) => format!("Incoming voice call from {caller}"),
        (false, true) => format!("Incoming video call from {caller}"),
        (true, false) => format!("Incoming group voice call from {caller}"),
        (true, true) => format!("Incoming group video call from {caller}"),
    };
    Some(NotificationRequest {
        chat_id: info.peer.clone(),
        title: LOCKED_TITLE.to_string(),
        body,
        play_sound: prefs.call_sounds,
    })
}

fn stays_quiet(chat: &ChatSummary, view: &FocusContext) -> bool {
    chat.id.as_str().ends_with("@newsletter")
        || chat.is_muted_at(wacore::time::now_secs())
        || (view.window_focused && view.active_chat.as_ref() == Some(&chat.id))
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
        // Before the reads are flushed, so a window left past the deadline reveals nothing.
        let _ = self.note_app_focus(focused, wacore::time::now_millis());
        self.window_focused = focused;
        if !focused {
            self.keep_draft();
        }
        if focused && let Some(chat_id) = &self.active_chat_id {
            self.notifier.close_chat(chat_id);
            self.flush_pending_reads();
        }
    }

    pub(super) fn close_alerts(&mut self) {
        for chat_id in self.alerted_chats.keys() {
            self.notifier.close_chat(chat_id);
        }
        self.alerted_chats.clear();
    }

    pub(super) fn notify_incoming(&mut self, msg: &UiMessage) {
        if self.app_lock.is_locked() {
            return;
        }
        let Some(chat) = self.chats.iter().find(|c| c.id == msg.chat_id) else {
            return;
        };
        let view = FocusContext {
            window_focused: self.window_focused,
            active_chat: self.active_chat_id.clone(),
        };
        if let Some(request) = notification_for(msg, chat, self.account.notifications, view) {
            self.alerted_chats.insert(chat.id.clone(), chat.clone());
            self.notifier.show(request);
        }
    }

    pub(super) fn notify_incoming_call(&mut self) {
        if self.app_lock.is_locked() {
            return;
        }
        let CallState::Incoming(info) = self.calls.state() else {
            return;
        };
        let caller = self
            .chats
            .iter()
            .find(|chat| chat.id == info.peer)
            .map(|chat| chat.title.to_string())
            .or_else(|| info.name_hint.clone())
            .or_else(|| {
                info.peer
                    .as_str()
                    .strip_suffix("@s.whatsapp.net")
                    .map(|digits| format!("+{digits}"))
            })
            .unwrap_or_else(|| "Unknown".to_string());
        let prefs = self.account.notifications;
        if let Some(request) = call_notification_for(info, &caller, prefs, self.window_focused) {
            self.notifier.show(request);
        }
    }

    pub(super) fn notify_reaction(&mut self, reaction: &ReactionAlert) {
        if self.app_lock.is_locked() {
            return;
        }
        let Some(chat) = self.chats.iter().find(|c| c.id == reaction.target.chat_id) else {
            return;
        };
        let view = FocusContext {
            window_focused: self.window_focused,
            active_chat: self.active_chat_id.clone(),
        };
        let prefs = self.account.notifications;
        if let Some(request) = reaction_notification_for(reaction, chat, prefs, view) {
            self.alerted_chats.insert(chat.id.clone(), chat.clone());
            self.notifier.show(request);
        }
    }

    pub(super) fn handle_notification_click(&mut self, chat_id: ChatId) -> Task<super::Message> {
        if self.chats.iter().all(|c| c.id != chat_id)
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
    use crate::model::{AuthState, BackendEvent, ThemeMode};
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
    fn messages_off_silences_direct_chats_and_groups() {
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
        assert_eq!(
            notification_for(&incoming(&group, "hi"), &group, prefs, away()),
            None
        );
    }

    fn reaction_to(target: UiMessage, emoji: &str) -> ReactionAlert {
        ReactionAlert {
            target: Box::new(target),
            reactor: Arc::from("Owen"),
            emoji: emoji.to_string(),
        }
    }

    fn mine(chat: &ChatSummary, text: &str) -> UiMessage {
        UiMessage {
            from_me: true,
            ..incoming(chat, text)
        }
    }

    #[test]
    fn a_reaction_to_my_message_is_worded_like_wa_web() {
        let direct = chat(CHAT_MAYA, false);
        let group = chat(CHAT_RUST_CORE, true);
        let prefs = NotificationPrefs::default();

        let request = reaction_notification_for(
            &reaction_to(mine(&direct, "ship it"), "👍"),
            &direct,
            prefs,
            away(),
        )
        .expect("notification");
        assert_eq!(request.title, "Maya Chen");
        assert_eq!(request.body, "Reacted 👍 to \"ship it\"");

        let request = reaction_notification_for(
            &reaction_to(mine(&group, "ship it"), "🎉"),
            &group,
            prefs,
            away(),
        )
        .expect("notification");
        assert_eq!(request.body, "Owen: Reacted 🎉 to \"ship it\"");

        let hidden = NotificationPrefs {
            show_previews: false,
            ..prefs
        };
        let request = reaction_notification_for(
            &reaction_to(mine(&direct, "ship it"), "👍"),
            &direct,
            hidden,
            away(),
        )
        .expect("notification");
        assert_eq!(request.body, "Reacted 👍 to a message");
    }

    #[test]
    fn with_previews_off_a_reaction_names_only_the_kind_of_message_it_landed_on() {
        use crate::model::{LinkPreview, MediaAttachment, MediaDownloadState, PollOptionView};
        let direct = chat(CHAT_MAYA, false);
        let hidden = NotificationPrefs {
            show_previews: false,
            ..NotificationPrefs::default()
        };
        let media = |kind, file_name: &str, duration_secs| MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                kind,
                mime_type: "application/octet-stream".to_string(),
                file_name: Some(file_name.to_string()),
                file_size_bytes: None,
                duration_secs,
                width: None,
                height: None,
                waveform: Vec::new(),
                local_path: None,
                thumb_path: None,
                thumbnail: None,
                download_state: MediaDownloadState::RemoteAvailable,
                direct_path: None,
                media_key: None,
                file_sha256: None,
                file_enc_sha256: None,
            }),
            caption: Some("secret caption".to_string()),
        };
        let cases = [
            (
                MessageContent::Link {
                    text: "secret plan https://example.com".to_string(),
                    preview: Box::new(LinkPreview {
                        url: "https://example.com".to_string(),
                        title: Some("secret title".to_string()),
                        description: None,
                        thumbnail: None,
                    }),
                },
                "Reacted 👍 to a message",
            ),
            (
                media(MediaKind::Image, "secret.jpg", None),
                "Reacted 👍 to \"Photo\"",
            ),
            (
                media(MediaKind::Video, "secret.mp4", Some(75)),
                "Reacted 👍 to \"Video (1:15)\"",
            ),
            (
                media(MediaKind::Document, "secret-salaries.pdf", None),
                "Reacted 👍 to \"Document\"",
            ),
            (
                media(MediaKind::VoiceNote, "ptt.ogg", Some(7)),
                "Reacted 👍 to \"Voice message (0:07)\"",
            ),
            (
                MessageContent::Poll {
                    question: "secret vote".to_string(),
                    options: vec![PollOptionView {
                        name: "secret option".to_string(),
                        votes: 0,
                        selected_by_me: false,
                    }],
                    total_votes: 0,
                },
                "Reacted 👍 to \"Poll\"",
            ),
        ];

        for (content, expected) in cases {
            let target = UiMessage {
                content,
                ..mine(&direct, "unused")
            };
            let request =
                reaction_notification_for(&reaction_to(target, "👍"), &direct, hidden, away())
                    .expect("notification");
            assert_eq!(request.body, expected);
            assert!(!request.body.contains("secret"), "{}", request.body);
        }
    }

    #[test]
    fn only_reactions_to_my_messages_notify_and_only_while_both_settings_are_on() {
        let direct = chat(CHAT_MAYA, false);
        let prefs = NotificationPrefs::default();
        let notifies = |alert: &ReactionAlert, prefs| {
            reaction_notification_for(alert, &direct, prefs, away()).is_some()
        };

        assert!(!notifies(
            &reaction_to(incoming(&direct, "hi"), "👍"),
            prefs
        ));
        assert!(!notifies(&reaction_to(mine(&direct, "hi"), ""), prefs));
        assert!(!notifies(
            &reaction_to(mine(&direct, "hi"), "👍"),
            NotificationPrefs {
                reactions: false,
                ..prefs
            }
        ));
        assert!(!notifies(
            &reaction_to(mine(&direct, "hi"), "👍"),
            NotificationPrefs {
                messages: false,
                ..prefs
            }
        ));
        assert!(notifies(&reaction_to(mine(&direct, "hi"), "👍"), prefs));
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
        assert_eq!(request.body, "New message");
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
        send_tones: std::sync::atomic::AtomicUsize,
        tone_invalidations: std::sync::atomic::AtomicUsize,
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

        fn play_send_tone(&self) {
            self.send_tones
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }

        fn invalidate_send_tones(&self) {
            self.tone_invalidations
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
    fn an_outgoing_tone_requires_opt_in_and_a_success_from_the_connected_account() {
        let (mut state, notifier) = watched_state("notify_outgoing");
        let owner = Arc::<str>::from("15550009999@s.whatsapp.net");
        state.auth = AuthState::Connected {
            self_jid: Arc::clone(&owner),
            self_name: String::new(),
            self_about: String::new(),
        };
        let sent = || BackendEvent::OutgoingMessageSent {
            owner: Arc::clone(&owner),
        };
        let plays = || {
            notifier
                .send_tones
                .load(std::sync::atomic::Ordering::Relaxed)
        };

        receive(&mut state, sent());
        assert_eq!(plays(), 0);
        state.account.notifications.outgoing_sounds = true;
        state.account.notifications.messages = false;
        receive(
            &mut state,
            BackendEvent::OutgoingMessageSent {
                owner: Arc::from("15550009888@s.whatsapp.net"),
            },
        );
        assert_eq!(plays(), 0);
        receive(&mut state, sent());
        assert_eq!(plays(), 1);
        assert!(notifier.shown().is_empty());

        state.auth = AuthState::Connecting;
        receive(&mut state, sent());
        assert_eq!(plays(), 1);
    }

    #[test]
    fn outgoing_cues_are_invalidated_on_pref_changes_and_owner_exit() {
        use crate::state::account::AccountAction;
        use std::sync::atomic::Ordering;

        let (mut state, notifier) = watched_state("notify_outgoing_invalidated");
        let count = || notifier.tone_invalidations.load(Ordering::Relaxed);
        let mut prefs = state.account.notifications;
        prefs.outgoing_sounds = true;
        let _ = state.update(Message::Account(AccountAction::SetNotifications(prefs)));
        assert_eq!(count(), 1);
        prefs.messages = !prefs.messages;
        let _ = state.update(Message::Account(AccountAction::SetNotifications(prefs)));
        assert_eq!(count(), 1, "incoming toggle is unrelated");
        prefs.outgoing_sounds = false;
        let _ = state.update(Message::Account(AccountAction::SetNotifications(prefs)));
        assert_eq!(count(), 2);

        state.auth = AuthState::Connected {
            self_jid: Arc::from("15550009999@s.whatsapp.net"),
            self_name: String::new(),
            self_about: String::new(),
        };
        receive(&mut state, BackendEvent::AuthChanged(AuthState::Connecting));
        assert_eq!(count(), 3);
        receive(&mut state, BackendEvent::AccountRemoved);
        assert_eq!(count(), 4);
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
    fn a_live_reaction_to_my_message_in_another_chat_notifies() {
        let (mut state, notifier) = watched_state("notify_reaction");
        let BackendEvent::LiveMessageReceived { message, .. } =
            live_message(&state, CHAT_OWEN, "see you at 8")
        else {
            unreachable!()
        };
        let reaction = ReactionAlert {
            target: Box::new(UiMessage {
                from_me: true,
                ..*message
            }),
            reactor: Arc::from("Owen"),
            emoji: "❤️".to_string(),
        };

        receive(
            &mut state,
            BackendEvent::LiveReactionReceived(reaction.clone()),
        );
        state.account.notifications.reactions = false;
        receive(&mut state, BackendEvent::LiveReactionReceived(reaction));

        let shown = notifier.shown();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].chat_id, ChatId::from(CHAT_OWEN));
        assert_eq!(shown[0].body, "Reacted ❤️ to \"see you at 8\"");
    }

    #[test]
    fn an_incoming_call_notifies_only_while_the_window_is_in_the_background() {
        use crate::backend::calls::{CallEvent, CallKey, IncomingOffer};
        let (mut state, notifier) = watched_state("notify_call");
        let ring = |key: &str| {
            BackendEvent::Call(Box::new(CallEvent::Incoming(IncomingOffer {
                key: CallKey(Arc::from(key)),
                peer: ChatId::from(CHAT_OWEN),
                name_hint: None,
                video: true,
                group: false,
            })))
        };

        receive(&mut state, ring("call-1"));
        assert!(notifier.shown().is_empty());

        state.reset_calls();
        let _ = state.update(Message::WindowFocusChanged(false));
        state.account.notifications.call_sounds = false;
        receive(&mut state, ring("call-2"));

        let shown = notifier.shown();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].title, "WhatsApp");
        assert_eq!(shown[0].body, "Incoming video call from Owen Brooks");
        assert!(!shown[0].play_sound);

        state.reset_calls();
        state.account.notifications.calls = false;
        receive(&mut state, ring("call-3"));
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
