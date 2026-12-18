use super::{AppState, Message};
use crate::model::{
    AppError, AuthState, ChatId, ComposerMode, DemoMode, MessageContent, QuotedMessage, UiMessage,
};
use crate::state::text_buffer::TextBuffer;
use iced::Task;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Unsent composer text per chat, kept on this computer like WA Web does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChatDrafts(BTreeMap<ChatId, Arc<str>>);

/// Reply targets and their preview metadata belong to this session only.
#[derive(Default)]
pub(super) struct ReplyDrafts {
    // Keep this identity through temporary disconnects; no old draft may
    // reappear if the backend reconnects as a different account.
    owner: Option<Arc<str>>,
    by_chat: BTreeMap<ChatId, ComposerMode>,
}

fn same_chat_quote(quote: &QuotedMessage, chat: &ChatId) -> bool {
    quote
        .origin_chat
        .as_ref()
        .is_none_or(|origin| origin == chat)
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("drafts.json")
}

impl ChatDrafts {
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(file(data_dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Blocking.
    pub fn save(&self, data_dir: &Path) -> Result<(), AppError> {
        let path = file(data_dir);
        if self.0.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(AppError::Io(format!("remove drafts: {e}")))
                }
                _ => Ok(()),
            };
        }
        let json =
            serde_json::to_vec(self).map_err(|e| AppError::Io(format!("encode drafts: {e}")))?;
        let partial = path.with_extension("json.part");
        std::fs::create_dir_all(data_dir)
            .and_then(|()| std::fs::write(&partial, json))
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|e| AppError::Io(format!("save drafts: {e}")))
    }

    pub fn get(&self, chat_id: &ChatId) -> Option<&str> {
        self.0.get(chat_id).map(AsRef::as_ref)
    }

    fn set(&mut self, chat_id: ChatId, text: &str) -> bool {
        if text.trim().is_empty() {
            return self.0.remove(&chat_id).is_some();
        }
        let changed = self.get(&chat_id) != Some(text);
        if changed {
            self.0.insert(chat_id, Arc::from(text));
        }
        changed
    }

    fn remove(&mut self, chat_id: &ChatId) -> bool {
        self.0.remove(chat_id).is_some()
    }
}

impl AppState {
    /// The draft shown in a chat's row; the open chat shows its text in the composer instead.
    pub fn draft_of(&self, chat_id: &ChatId) -> Option<&str> {
        if self.active_chat_id.as_ref() == Some(chat_id) {
            return None;
        }
        self.chat_drafts.get(chat_id)
    }

    pub(super) fn keep_draft(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        let text = self.composer.text().to_string();
        if !text.trim().is_empty()
            && (matches!(self.auth, AuthState::Connected { .. })
                || self.reply_drafts.owner.is_some())
            && match &self.composer_mode {
                ComposerMode::ReplyingTo(quote) => {
                    same_chat_quote(quote, &chat_id)
                        && (quote.origin_chat.is_some()
                            || self.messages.iter().any(|message| {
                                message.chat_id == chat_id && message.id == quote.message_id
                            }))
                }
                ComposerMode::ReplyUnavailable => true,
                ComposerMode::Normal => false,
            }
        {
            self.reply_drafts
                .by_chat
                .insert(chat_id.clone(), self.composer_mode.clone());
        } else {
            self.reply_drafts.by_chat.remove(&chat_id);
        }
        if self.chat_drafts.set(chat_id, &text) {
            self.drafts_dirty = true;
        }
    }

    pub(super) fn restore_draft(&mut self, chat_id: &ChatId) {
        self.composer = self
            .chat_drafts
            .get(chat_id)
            .map_or_else(TextBuffer::default, TextBuffer::new);
        self.composer_mode = self
            .reply_drafts
            .by_chat
            .remove(chat_id)
            .unwrap_or_default();
    }

    /// A known lost quote must not quietly turn the next Enter into a plain
    /// send. The unavailable strip keeps the text editable and offers Cancel.
    pub(super) fn invalidate_reply_draft(
        &mut self,
        chat_id: &ChatId,
        invalid: impl Fn(&QuotedMessage) -> bool,
    ) {
        let update = |mode: &mut ComposerMode| {
            if let ComposerMode::ReplyingTo(quote) = mode
                && same_chat_quote(quote, chat_id)
                && invalid(quote)
            {
                *mode = ComposerMode::ReplyUnavailable;
            }
        };
        self.with_reply_draft_modes(chat_id, update);
    }

    pub(super) fn refresh_reply_draft_text(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        new_text: &str,
    ) {
        self.with_reply_draft_modes(chat_id, |mode| {
            if let ComposerMode::ReplyingTo(quote) = mode
                && same_chat_quote(quote, chat_id)
                && quote.message_id.as_ref() == message_id
            {
                let line = new_text.replace(['\n', '\r'], " ");
                let mut chars = line.chars();
                quote.preview = chars.by_ref().take(96).collect();
                if chars.next().is_some() {
                    quote.preview.push_str("...");
                }
            }
        });
    }

    fn with_reply_draft_modes(&mut self, chat_id: &ChatId, update: impl Fn(&mut ComposerMode)) {
        if self.active_chat_id.as_ref() == Some(chat_id) {
            update(&mut self.composer_mode);
        }
        if let Some(mode) = self.reply_drafts.by_chat.get_mut(chat_id) {
            update(mode);
        }
    }

    pub(super) fn check_reply_draft_page(&mut self, chat: &ChatId, messages: &[UiMessage]) {
        if self.reply_drafts.by_chat.contains_key(chat)
            || (self.active_chat_id.as_ref() == Some(chat)
                && matches!(self.composer_mode, ComposerMode::ReplyingTo(_)))
        {
            // An absent row does not prove deletion in a bounded window.
            for message in messages.iter().filter(|message| &message.chat_id == chat) {
                self.check_reply_draft_replacement(message);
            }
        }
    }

    pub(super) fn check_reply_draft_replacement(&mut self, message: &UiMessage) {
        self.invalidate_reply_draft(&message.chat_id, |quote| {
            quote.message_id == message.id
                && (matches!(
                    message.content,
                    MessageContent::Revoked | MessageContent::Withheld(_)
                ) || quote
                    .sender_jid
                    .as_ref()
                    .is_some_and(|sender| *sender != message.sender_jid))
        });
    }

    pub(super) fn reply_drafts_auth_changed(&mut self, auth: &AuthState) {
        if matches!(
            auth,
            AuthState::LoggedOut { .. } | AuthState::NeedsPairing { .. }
        ) {
            return; // the account reset has already cleared the draft store
        }
        if self.reply_drafts.owner.is_none()
            && let AuthState::Connected { self_jid, .. } = &self.auth
        {
            self.reply_drafts.owner = Some(self_jid.clone());
        }
        if let AuthState::Connected { self_jid, .. } = auth {
            if self
                .reply_drafts
                .owner
                .as_ref()
                .is_some_and(|owner| owner != self_jid)
            {
                self.drop_all_drafts();
            }
            self.reply_drafts.owner = Some(self_jid.clone());
        }
    }

    fn drop_reply_drafts(&mut self) {
        self.reply_drafts = ReplyDrafts::default();
        self.composer_mode = ComposerMode::Normal;
    }

    pub(super) fn drop_draft(&mut self, chat_id: &ChatId) {
        self.reply_drafts.by_chat.remove(chat_id);
        if self.chat_drafts.remove(chat_id) {
            self.drafts_dirty = true;
        }
    }

    pub(super) fn drop_all_drafts(&mut self) {
        self.drafts_dirty = true;
        self.chat_drafts = ChatDrafts::default();
        self.drop_reply_drafts();
        self.composer.clear();
    }

    fn draft_snapshot(&mut self) -> Option<DraftSnapshot> {
        if !std::mem::take(&mut self.drafts_dirty)
            || !matches!(self.config.demo_mode, DemoMode::Live)
        {
            return None;
        }
        self.draft_generation += 1;
        Some(DraftSnapshot {
            written: Arc::clone(&self.drafts_written),
            generation: self.draft_generation,
            drafts: self.chat_drafts.clone(),
            dir: self.config.data_dir.clone(),
        })
    }

    pub(super) fn take_draft_save(&mut self) -> Option<Task<Message>> {
        let snapshot = self.draft_snapshot()?;
        Some(
            Task::future(async move {
                let _ = tokio::task::spawn_blocking(move || snapshot.write()).await;
            })
            .discard(),
        )
    }

    /// Blocking, for quitting, when a spawned save might never run.
    pub(super) fn save_drafts_now(&mut self) {
        self.keep_draft();
        if let Some(snapshot) = self.draft_snapshot() {
            snapshot.write();
        }
    }
}

/// Saves finish in any order, so each carries a generation and an older one never
/// overwrites a newer one, such as a save racing the erase at logout.
struct DraftSnapshot {
    written: Arc<Mutex<u64>>,
    generation: u64,
    drafts: ChatDrafts,
    dir: PathBuf,
}

impl DraftSnapshot {
    fn write(self) {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if self.generation <= *written {
            return;
        }
        match self.drafts.save(&self.dir) {
            Ok(()) => *written = self.generation,
            Err(e) => log::warn!("{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ChatDrafts;
    use crate::backend::test_support::temp_dir;
    use crate::model::{BackendEvent, ChatId, ThemeMode};
    use crate::state::Message;
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use crate::views::test_support::demo_state_with;

    fn open(state: &mut crate::state::AppState, chat: &str) {
        let _ = state.update(Message::SelectChat(ChatId::from(chat)));
    }

    #[test]
    fn a_draft_waits_in_its_chat_and_shows_in_the_chat_list() {
        let mut state = demo_state_with("drafts_switch", ThemeMode::Dark, false);
        let (maya, owen) = (ChatId::from(CHAT_MAYA), ChatId::from(CHAT_OWEN));
        open(&mut state, CHAT_MAYA);
        state.type_draft("half a thought");

        open(&mut state, CHAT_OWEN);
        assert!(state.composer.is_empty());
        assert_eq!(state.draft_of(&maya), Some("half a thought"));
        assert_eq!(state.draft_of(&owen), None);

        open(&mut state, CHAT_MAYA);
        assert_eq!(state.composer.text(), "half a thought");
        assert_eq!(state.draft_of(&maya), None);
    }

    #[test]
    fn clearing_the_composer_or_sending_removes_the_draft() {
        let mut state = demo_state_with("drafts_clear", ThemeMode::Dark, false);
        let maya = ChatId::from(CHAT_MAYA);
        open(&mut state, CHAT_MAYA);
        state.type_draft("to be sent");
        let _ = state.update(Message::SendComposerMessage);
        open(&mut state, CHAT_OWEN);
        assert_eq!(state.draft_of(&maya), None);

        open(&mut state, CHAT_MAYA);
        state.type_draft("   ");
        open(&mut state, CHAT_OWEN);
        assert_eq!(state.draft_of(&maya), None);
    }

    #[test]
    fn a_save_that_finishes_late_never_brings_back_erased_drafts() {
        let dir = temp_dir("drafts_order");
        let written = std::sync::Arc::default();
        let mut kept = ChatDrafts::default();
        kept.set(ChatId::from(CHAT_MAYA), "private words");
        let snapshot = |generation, drafts: &ChatDrafts| super::DraftSnapshot {
            written: std::sync::Arc::clone(&written),
            generation,
            drafts: drafts.clone(),
            dir: dir.clone(),
        };
        let stale = snapshot(1, &kept);
        let erase = snapshot(2, &ChatDrafts::default());

        erase.write();
        stale.write();

        assert!(!dir.join("drafts.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn drafts_survive_a_restart_and_are_erased_on_logout() {
        let dir = temp_dir("drafts_file");
        let mut drafts = ChatDrafts::default();
        assert!(drafts.set(ChatId::from(CHAT_MAYA), "see you at 5"));
        drafts.save(&dir).expect("save");
        assert_eq!(ChatDrafts::load(&dir), drafts);

        ChatDrafts::default().save(&dir).expect("save empty");
        assert!(!dir.join("drafts.json").exists());
        assert_eq!(ChatDrafts::load(&dir), ChatDrafts::default());

        let mut state = demo_state_with("drafts_logout", ThemeMode::Dark, false);
        open(&mut state, CHAT_MAYA);
        state.type_draft("private words");
        open(&mut state, CHAT_OWEN);
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::AuthChanged(
            crate::model::AuthState::LoggedOut {
                reason: "Removed from the phone".into(),
            },
        ))));
        assert_eq!(state.draft_of(&ChatId::from(CHAT_MAYA)), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod reply_tests {
    use crate::backend::BackendHandle;
    use crate::backend::test_support::temp_dir;
    use crate::model::{
        AuthState, BackendCommand, BackendEvent, ChatId, ComposerMode, MessageContent,
        QuotedMessage, ThemeMode, Withheld,
    };
    use crate::state::demo_seed::{CHAT_MAYA, CHAT_OWEN};
    use crate::state::{AppState, Message};
    use crate::views::test_support::{demo_state_with, shows_label};
    use std::sync::Arc;

    const TEXT: &str = "Yes, that time works.";
    const PREVIEW: &str = "Synthetic reply preview marker";

    fn open(state: &mut AppState, chat: &str) {
        let _ = state.update(Message::SelectChat(ChatId::from(chat)));
    }

    fn replying(
        label: &str,
    ) -> (
        AppState,
        QuotedMessage,
        async_channel::Receiver<BackendCommand>,
    ) {
        let mut state = demo_state_with(label, ThemeMode::Dark, true);
        let target = state
            .messages
            .iter()
            .find(|message| matches!(message.content, MessageContent::Text(_)))
            .expect("synthetic text note");
        let quote = QuotedMessage {
            message_id: target.id.clone(),
            sender_name: target.sender_name.clone(),
            sender_color_idx: target.sender_color_idx,
            preview: PREVIEW.to_string(),
            media_badge: None,
            sender_jid: Some(target.sender_jid.clone()),
            origin_chat: Some(target.chat_id.clone()),
        };
        let _ = state.update(Message::StartReply(quote.clone()));
        state.type_draft(TEXT);
        let (backend, commands) =
            BackendHandle::with_command_receiver(&temp_dir(label)).expect("backend");
        state.backend = Some(backend);
        (state, quote, commands)
    }

    fn switch(state: &mut AppState) {
        open(state, CHAT_OWEN);
        assert!(state.composer.is_empty());
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        open(state, CHAT_MAYA);
    }

    fn sent(
        commands: &async_channel::Receiver<BackendCommand>,
    ) -> Vec<(ChatId, String, Option<QuotedMessage>)> {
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
            .collect()
    }

    fn send_over_fixture_backend(state: &mut AppState) {
        // Preserve the synthetic navigation fixture until the only real entry
        // point being asserted, SendText, is intercepted by the fake channel.
        state.demo_store = None;
        let _ = state.update(Message::SendComposerMessage);
    }

    #[test]
    fn a_typed_reply_restores_its_visible_quote_and_send_command_only_in_its_chat() {
        let (mut state, quote, commands) = replying("reply-draft-switch");
        open(&mut state, CHAT_OWEN);
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        assert!(!shows_label(&state, PREVIEW));
        assert!(sent(&commands).is_empty());
        open(&mut state, CHAT_MAYA);
        assert_eq!(state.composer.text(), TEXT);
        assert_eq!(state.composer_mode, ComposerMode::ReplyingTo(quote.clone()));
        assert!(shows_label(&state, PREVIEW));
        assert!(sent(&commands).is_empty());
        send_over_fixture_backend(&mut state);
        assert_eq!(
            sent(&commands),
            [(ChatId::from(CHAT_MAYA), TEXT.into(), Some(quote))]
        );
    }

    #[test]
    fn cancelling_the_quote_preserves_plain_text_even_after_another_switch() {
        let (mut state, _, commands) = replying("reply-draft-cancel");
        switch(&mut state);
        let _ = state.update(Message::CancelComposerMode);
        switch(&mut state);
        assert_eq!(state.composer.text(), TEXT);
        assert_eq!(state.composer_mode, ComposerMode::Normal);
        send_over_fixture_backend(&mut state);
        assert_eq!(
            sent(&commands),
            [(ChatId::from(CHAT_MAYA), TEXT.into(), None)]
        );
    }

    #[test]
    fn lost_quote_keeps_text_but_cannot_silently_send_it_plain() {
        for replaced in 0..3 {
            let (mut state, quote, commands) =
                replying(&format!("reply-draft-unavailable-{replaced}"));
            let mut target = state
                .messages
                .iter()
                .find(|msg| msg.id == quote.message_id)
                .unwrap()
                .clone();
            open(&mut state, CHAT_OWEN);
            let event = match replaced {
                0 => BackendEvent::MessageRevoked {
                    chat_id: target.chat_id,
                    message_id: target.id,
                },
                1 => {
                    target.content = MessageContent::Withheld(Withheld::ViewOnce);
                    BackendEvent::MessageUpserted(Box::new(target))
                }
                _ => {
                    target.content = MessageContent::Withheld(Withheld::ViewOnce);
                    BackendEvent::MessagesLoaded {
                        chat_id: target.chat_id.clone(),
                        messages: vec![target],
                        has_more_local: true,
                        prepend: false,
                    }
                }
            };
            let _ = state.update(Message::BackendEvent(Box::new(event)));
            open(&mut state, CHAT_MAYA);
            assert_eq!(state.composer.text(), TEXT);
            assert_eq!(state.composer_mode, ComposerMode::ReplyUnavailable);
            assert!(shows_label(&state, "Reply target unavailable"));
            assert!(!shows_label(&state, PREVIEW));
            send_over_fixture_backend(&mut state);
            assert!(sent(&commands).is_empty());
            assert_eq!(state.composer.text(), TEXT);
            let _ = state.update(Message::CancelComposerMode);
            send_over_fixture_backend(&mut state);
            assert_eq!(
                sent(&commands),
                [(ChatId::from(CHAT_MAYA), TEXT.into(), None)]
            );
        }
    }

    #[test]
    fn an_edit_or_an_ordinary_content_update_keeps_the_same_reply() {
        let (mut state, quote, commands) = replying("reply-draft-edit");
        open(&mut state, CHAT_OWEN);
        let chat_id = ChatId::from(CHAT_MAYA);
        let _ = state.update(Message::BackendEvent(Box::new(
            BackendEvent::MessageEdited {
                chat_id: chat_id.clone(),
                message_id: quote.message_id.clone(),
                new_text: "edited source".to_string(),
            },
        )));
        let feature = crate::backend::api::FeatureEvent::MessageContentChanged {
            chat_id: chat_id.clone(),
            message_id: quote.message_id.clone(),
            content: MessageContent::Text("edited source".to_string()),
        };
        let _ = state.update(Message::BackendEvent(Box::new(BackendEvent::Feature(
            Box::new(feature),
        ))));
        open(&mut state, CHAT_MAYA);
        let new_quote = QuotedMessage {
            preview: "edited source".to_string(),
            ..quote
        };
        assert_eq!(
            state.composer_mode,
            ComposerMode::ReplyingTo(new_quote.clone())
        );
        send_over_fixture_backend(&mut state);
        assert_eq!(sent(&commands), [(chat_id, TEXT.into(), Some(new_quote))]);
    }

    #[test]
    fn chat_removal_logout_or_a_different_account_cannot_restore_reply_drafts() {
        for reason in 0..3 {
            let (mut state, _, commands) = replying(&format!("reply-draft-scope-{reason}"));
            open(&mut state, CHAT_OWEN);
            let event = match reason {
                0 => BackendEvent::ChatRemoved(ChatId::from(CHAT_MAYA)),
                1 => BackendEvent::AuthChanged(AuthState::LoggedOut {
                    reason: String::new(),
                }),
                _ => {
                    let _ = state.update(Message::BackendEvent(Box::new(
                        BackendEvent::AuthChanged(AuthState::Disconnected {
                            reason: "synthetic network drop".into(),
                        }),
                    )));
                    BackendEvent::AuthChanged(AuthState::Connected {
                        self_jid: Arc::from("some-other-test-account"),
                        self_name: String::new(),
                        self_about: String::new(),
                    })
                }
            };
            let _ = state.update(Message::BackendEvent(Box::new(event)));
            open(&mut state, CHAT_MAYA);
            assert!(state.composer.is_empty());
            assert_eq!(state.composer_mode, ComposerMode::Normal);
            assert!(sent(&commands).is_empty());
        }
    }

    #[test]
    fn a_saved_text_draft_does_not_serialize_quote_metadata() {
        let (mut state, _, _) = replying("reply-draft-on-disk");
        open(&mut state, CHAT_OWEN);
        let dir = temp_dir("reply-draft-json");
        state.chat_drafts.save(&dir).expect("draft saved");
        let serialized = std::fs::read_to_string(dir.join("drafts.json")).unwrap();
        assert!(serialized.contains(TEXT));
        assert!(!serialized.contains(PREVIEW));
        assert!(!serialized.contains("message_id"));
    }
}
