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
        self.mark_private_reply_body(chat_id);
    }

    fn mark_private_reply_body(&mut self, chat_id: ChatId) {
        if self.reply_drafts.private_bodies.insert(chat_id) {
            // A captured snapshot is not an acknowledgement of a disk write.
            self.pending_private_scrub_generation = Some(self.draft_generation + 1);
            self.drafts_dirty = true;
        }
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

    fn acknowledge_private_scrub(&mut self, committed: u64) {
        if self
            .pending_private_scrub_generation
            .is_some_and(|required| committed >= required)
        {
            self.pending_private_scrub_generation = None;
        }
    }

    /// Blocking, for quitting, when a spawned save might never run.
    pub(super) fn save_drafts_now(&mut self) {
        self.keep_draft();
        if self.pending_private_scrub_generation.is_some() {
            let committed = *self
                .drafts_written
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.acknowledge_private_scrub(committed);
            // Retry at most once from the current, filtered drafts. An old attempt
            // may have failed or may still be waiting to acquire the write lock.
            self.drafts_dirty |= self.pending_private_scrub_generation.is_some();
        }
        if let Some(snapshot) = self.draft_snapshot()
            && let Some(committed) = snapshot.write()
        {
            self.acknowledge_private_scrub(committed);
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
    fn write(self) -> Option<u64> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        if self.generation <= *written {
            return Some(*written);
        }
        match self.drafts.save(&self.dir) {
            Ok(()) => {
                *written = self.generation;
                Some(self.generation)
            }
            Err(e) => {
                log::warn!("{e}");
                None
            }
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

        assert_eq!(erase.write(), Some(2));
        assert_eq!(stale.write(), Some(2));

        assert!(!dir.join("drafts.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn scrub_fixture(label: &str) -> (crate::state::AppState, ChatId, ChatId) {
        let mut state = demo_state_with(label, ThemeMode::Dark, false);
        assert!(state.active_chat_id.is_none());
        state.config.data_dir = temp_dir(label);
        state.config.demo_mode = crate::model::DemoMode::Live;
        let private = ChatId::from(CHAT_MAYA);
        let plain = ChatId::from(CHAT_OWEN);
        state
            .chat_drafts
            .set(private.clone(), "fictional legacy body");
        state.chat_drafts.set(plain.clone(), "ordinary control");
        state.drafts_dirty = true;
        assert_eq!(
            state
                .draft_snapshot()
                .expect("initial fixture snapshot")
                .write(),
            Some(1)
        );
        (state, private, plain)
    }

    #[test]
    fn successful_targeted_scrub_preserves_plain_draft_and_fences_delayed_snapshot() {
        let (mut state, private, plain) = scrub_fixture("targeted-draft-scrub-success");
        state.drafts_dirty = true;
        let delayed = state.draft_snapshot().expect("pre-scrub snapshot");
        assert_eq!(delayed.drafts.get(&private), Some("fictional legacy body"));
        state.mark_private_reply_body(private.clone());
        let scrub = state.draft_snapshot().expect("filtered scrub");
        let generation = scrub.generation;

        assert_eq!(scrub.write(), Some(generation));
        assert_eq!(delayed.write(), Some(generation));
        state.save_drafts_now();
        assert_eq!(state.draft_generation, generation);
        assert_eq!(state.pending_private_scrub_generation, None);

        assert_eq!(
            *state.drafts_written.lock().expect("generation"),
            generation
        );
        let disk = ChatDrafts::load(&state.config.data_dir);
        assert_eq!(disk.get(&plain), Some("ordinary control"));
        assert_eq!(disk.get(&private), None);
        assert_eq!(
            state.chat_drafts.get(&private),
            Some("fictional legacy body")
        );
    }

    #[test]
    fn failed_targeted_scrub_retries_on_idle_quit_after_storage_recovers() {
        let (mut state, private, plain) = scrub_fixture("targeted-draft-scrub-failure");
        let committed = *state.drafts_written.lock().expect("initial generation");
        state.drafts_dirty = true;
        let delayed = state.draft_snapshot().expect("pre-scrub snapshot");
        let delayed_generation = delayed.generation;
        state.mark_private_reply_body(private.clone());
        let scrub = state.draft_snapshot().expect("filtered scrub");

        // A directory at the temporary filename deterministically fails writing
        // even when tests run as a privileged user. Only fictional data is used.
        let blocked = super::file(&state.config.data_dir).with_extension("json.part");
        std::fs::create_dir(&blocked).expect("fixture fault");
        let required = scrub.generation;
        assert_eq!(scrub.write(), None);
        assert_eq!(state.pending_private_scrub_generation, Some(required));
        assert_eq!(
            *state.drafts_written.lock().expect("no false ack"),
            committed
        );
        assert_eq!(
            ChatDrafts::load(&state.config.data_dir).get(&private),
            Some("fictional legacy body")
        );
        std::fs::remove_dir(&blocked).expect("storage recovered");

        // The old generation may still finish after an unsuccessful scrub.
        assert_eq!(delayed.write(), Some(delayed_generation));
        assert_eq!(
            *state.drafts_written.lock().expect("delayed generation"),
            delayed_generation
        );
        state.save_drafts_now();
        assert_eq!(state.pending_private_scrub_generation, None);
        assert_eq!(
            *state.drafts_written.lock().expect("recovered scrub ACK"),
            required + 1
        );

        let disk = ChatDrafts::load(&state.config.data_dir);
        assert_eq!(disk.get(&plain), Some("ordinary control"));
        assert_eq!(
            disk.get(&private),
            None,
            "recovered storage still needs the pending scrub"
        );
    }

    #[test]
    fn ordinary_snapshots_keep_existing_ack_and_non_retry_behavior() {
        let (mut state, _, plain) = scrub_fixture("ordinary-draft-snapshot-failure");
        state.chat_drafts.set(plain.clone(), "new ordinary content");
        state.drafts_dirty = true;
        let ordinary = state.draft_snapshot().expect("ordinary update");
        let committed = ordinary.generation;
        assert_eq!(ordinary.write(), Some(committed));

        state
            .chat_drafts
            .set(plain.clone(), "failed ordinary change");
        state.drafts_dirty = true;
        let failed = state
            .draft_snapshot()
            .expect("ordinary update with temporary fault");
        let blocked = super::file(&state.config.data_dir).with_extension("json.part");
        std::fs::create_dir(&blocked).expect("fixture fault");
        assert_eq!(failed.write(), None);
        std::fs::remove_dir(&blocked).expect("storage recovered");
        state.save_drafts_now();

        assert_eq!(state.pending_private_scrub_generation, None);
        assert_eq!(
            *state.drafts_written.lock().expect("committed ordinary ACK"),
            committed
        );
        assert_eq!(
            ChatDrafts::load(&state.config.data_dir).get(&plain),
            Some("new ordinary content")
        );
    }

    #[test]
    fn old_commit_cannot_ack_a_later_private_mark() {
        let (mut state, first_private, plain) = scrub_fixture("two-private-draft-marks");
        let later_private = ChatId::from(crate::state::demo_seed::CHAT_RUST_CORE);
        state
            .chat_drafts
            .set(later_private.clone(), "second fictional legacy body");
        state.drafts_dirty = true;
        assert_eq!(
            state
                .draft_snapshot()
                .expect("second fixture snapshot")
                .write(),
            Some(2)
        );

        state.mark_private_reply_body(first_private.clone());
        let earlier_scrub = state.draft_snapshot().expect("first filtered snapshot");
        let earlier = earlier_scrub.generation;
        state.mark_private_reply_body(later_private.clone());
        assert_eq!(state.pending_private_scrub_generation, Some(earlier + 1));
        assert_eq!(earlier_scrub.write(), Some(earlier));
        let before_retry = ChatDrafts::load(&state.config.data_dir);
        assert_eq!(before_retry.get(&first_private), None);
        assert_eq!(
            before_retry.get(&later_private),
            Some("second fictional legacy body")
        );

        state.save_drafts_now();

        assert_eq!(state.pending_private_scrub_generation, None);
        assert_eq!(
            *state.drafts_written.lock().expect("second scrub ACK"),
            earlier + 1
        );
        let disk = ChatDrafts::load(&state.config.data_dir);
        assert_eq!(disk.get(&first_private), None);
        assert_eq!(disk.get(&later_private), None);
        assert_eq!(disk.get(&plain), Some("ordinary control"));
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
