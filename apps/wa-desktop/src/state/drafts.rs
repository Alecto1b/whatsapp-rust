use super::{AppState, Message};
use crate::model::{
    AppError, AuthState, ChatId, ComposerMode, DemoMode, MessageContent, QuotedMessage, UiMessage,
};
use crate::state::text_buffer::TextBuffer;
use iced::Task;
use iced::widget::text_editor::Action;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Unsent composer text per chat, kept on this computer like WA Web does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChatDrafts(BTreeMap<ChatId, Arc<str>>);

/// Reply targets are kept only in memory, in the active account session.
#[derive(Default)]
pub(super) struct ReplyDrafts {
    owner: Option<Arc<str>>,
    by_chat: BTreeMap<ChatId, ComposerMode>,
    // Private group replies already resume as text. Keep that body scoped to its owner
    // without retaining the group quote or changing the on-disk draft format.
    private_bodies: BTreeSet<ChatId>,
}

pub(super) fn conflicts_with_quote(
    chat_id: &ChatId,
    row: &UiMessage,
    quote: &QuotedMessage,
) -> bool {
    &row.chat_id == chat_id
        && row.id == quote.message_id
        && (matches!(
            row.content,
            MessageContent::Revoked | MessageContent::Withheld(_)
        ) || quote
            .sender_jid
            .as_ref()
            .is_some_and(|sender| sender != &row.sender_jid))
}

fn usable_reply_owner(auth: &AuthState) -> Option<&Arc<str>> {
    // The backend can publish Connected before a PN or LID is available.
    let AuthState::Connected { self_jid, .. } = auth else {
        return None;
    };
    (!self_jid.is_empty() && self_jid.as_ref() != "me").then_some(self_jid)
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

    fn seed_reply_draft_owner(&mut self) {
        if self.reply_drafts.owner.is_none() {
            self.reply_drafts.owner = usable_reply_owner(&self.auth).cloned();
        }
    }

    pub(super) fn can_start_private_reply(&mut self) -> bool {
        self.seed_reply_draft_owner();
        let connected_without_identity = matches!(self.auth, AuthState::Connected { .. })
            && usable_reply_owner(&self.auth).is_none();
        self.is_demo_mode() || (self.reply_drafts.owner.is_some() && !connected_without_identity)
    }

    pub(super) fn note_private_reply_body(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        if self.composer.text().trim().is_empty()
            || !matches!(&self.composer_mode, ComposerMode::ReplyingTo(quote)
                if quote.origin_chat.as_ref().is_some_and(|origin| origin != &chat_id))
        {
            return;
        }
        self.seed_reply_draft_owner();
        // Even previously saved, unchanged text now belongs to a private reply.
        self.drafts_dirty |= self.reply_drafts.private_bodies.insert(chat_id);
    }

    pub(super) fn apply_draft_editor_action(&mut self, action: Action) -> bool {
        if !self.composer.perform(action) {
            return false;
        }

        // Only an explicitly empty editor starts a new body. Even a full
        // selection overwrite may be a near-copy of the private text.
        if self.composer.is_empty()
            && let Some(chat_id) = &self.active_chat_id
            && self.reply_drafts.private_bodies.remove(chat_id)
        {
            self.drafts_dirty |= self.chat_drafts.remove(chat_id);
        }
        self.note_private_reply_body();
        true
    }

    pub(super) fn keep_draft(&mut self) {
        let Some(chat_id) = self.active_chat_id.clone() else {
            return;
        };
        self.seed_reply_draft_owner();
        self.note_private_reply_body();
        let text = self.composer.text().to_string();
        let scoped =
            !text.trim().is_empty() && (self.is_demo_mode() || self.reply_drafts.owner.is_some());
        let park = scoped
            && match &self.composer_mode {
                ComposerMode::ReplyingTo(quote) => quote.origin_chat.as_ref() == Some(&chat_id),
                ComposerMode::ReplyUnavailable => true,
                ComposerMode::Normal => false,
            };
        if park {
            self.reply_drafts
                .by_chat
                .insert(chat_id.clone(), self.composer_mode.clone());
        } else {
            self.reply_drafts.by_chat.remove(&chat_id);
        }
        if text.trim().is_empty() {
            self.reply_drafts.private_bodies.remove(&chat_id);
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
        let mode = self
            .reply_drafts
            .by_chat
            .remove(chat_id)
            .unwrap_or_default();
        self.composer_mode = match mode {
            ComposerMode::ReplyingTo(quote)
                if self
                    .messages
                    .iter()
                    .any(|row| conflicts_with_quote(chat_id, row, &quote)) =>
            {
                ComposerMode::ReplyUnavailable
            }
            mode => mode,
        };
    }

    pub(super) fn invalidate_ordinary_reply(
        &mut self,
        chat_id: &ChatId,
        matches_target: impl Fn(&QuotedMessage) -> bool,
    ) {
        self.with_reply_modes(chat_id, |mode| {
            if let ComposerMode::ReplyingTo(quote) = mode
                && quote.origin_chat.as_ref() == Some(chat_id)
                && matches_target(quote)
            {
                *mode = ComposerMode::ReplyUnavailable;
            }
        });
    }

    fn with_reply_modes(&mut self, chat_id: &ChatId, update: impl Fn(&mut ComposerMode)) {
        if self.active_chat_id.as_ref() == Some(chat_id) {
            update(&mut self.composer_mode);
        }
        if let Some(mode) = self.reply_drafts.by_chat.get_mut(chat_id) {
            update(mode);
        }
    }

    pub(super) fn update_ordinary_quote(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        update: impl Fn(&mut QuotedMessage),
    ) {
        self.with_reply_modes(chat_id, |mode| {
            if let ComposerMode::ReplyingTo(quote) = mode
                && quote.origin_chat.as_ref() == Some(chat_id)
                && quote.message_id.as_ref() == message_id
            {
                update(quote);
            }
        });
    }

    pub(super) fn check_ordinary_reply_rows(&mut self, chat_id: &ChatId, rows: &[UiMessage]) {
        // A bounded page may legitimately not include the target.
        self.invalidate_ordinary_reply(chat_id, |quote| {
            rows.iter()
                .any(|row| conflicts_with_quote(chat_id, row, quote))
        });
    }

    pub(super) fn reply_drafts_auth_changed(&mut self, auth: &AuthState) {
        if matches!(
            auth,
            AuthState::LoggedOut { .. } | AuthState::NeedsPairing { .. }
        ) {
            return;
        }
        self.seed_reply_draft_owner();
        if let Some(self_jid) = usable_reply_owner(auth) {
            if self
                .reply_drafts
                .owner
                .as_ref()
                .is_some_and(|owner| owner != self_jid)
            {
                self.clear_reply_drafts();
            }
            self.reply_drafts.owner = Some(Arc::clone(self_jid));
        }
    }

    pub(super) fn clear_reply_drafts(&mut self) {
        let replies = std::mem::take(&mut self.reply_drafts);
        let active_private_body = self
            .active_chat_id
            .as_ref()
            .is_some_and(|chat_id| replies.private_bodies.contains(chat_id));
        for chat_id in replies.by_chat.into_keys().chain(replies.private_bodies) {
            self.drafts_dirty |= self.chat_drafts.remove(&chat_id);
        }
        if active_private_body || !matches!(self.composer_mode, ComposerMode::Normal) {
            if let Some(chat_id) = &self.active_chat_id {
                self.drafts_dirty |= self.chat_drafts.remove(chat_id);
            }
            self.composer.clear();
            self.composer_mode = ComposerMode::Normal;
        }
    }

    pub(super) fn drop_draft(&mut self, chat_id: &ChatId) {
        self.reply_drafts.by_chat.remove(chat_id);
        self.reply_drafts.private_bodies.remove(chat_id);
        if self.chat_drafts.remove(chat_id) {
            self.drafts_dirty = true;
        }
    }

    pub(super) fn drop_all_drafts(&mut self) {
        self.clear_reply_drafts();
        self.drafts_dirty = true;
        self.chat_drafts = ChatDrafts::default();
        self.composer.clear();
    }

    fn draft_snapshot(&mut self) -> Option<DraftSnapshot> {
        if !std::mem::take(&mut self.drafts_dirty)
            || !matches!(self.config.demo_mode, DemoMode::Live)
        {
            return None;
        }
        self.draft_generation += 1;
        // Only private-origin bodies are session-only. Keep their text available
        // in memory without serializing it as an unowned, ordinary draft.
        let mut drafts = self.chat_drafts.clone();
        for chat_id in &self.reply_drafts.private_bodies {
            drafts.remove(chat_id);
        }
        Some(DraftSnapshot {
            written: Arc::clone(&self.drafts_written),
            generation: self.draft_generation,
            drafts,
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
