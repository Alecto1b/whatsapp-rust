use super::{AppState, Message};
use crate::model::{AppError, ChatId, DemoMode};
use crate::state::text_buffer::TextBuffer;
use iced::Task;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Unsent composer text per chat, kept on this computer like WA Web does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ChatDrafts(BTreeMap<ChatId, Arc<str>>);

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
        if self.chat_drafts.set(chat_id, &text) {
            self.drafts_dirty = true;
        }
    }

    pub(super) fn restore_draft(&mut self, chat_id: &ChatId) {
        self.composer = self
            .chat_drafts
            .get(chat_id)
            .map_or_else(TextBuffer::default, TextBuffer::new);
    }

    pub(super) fn drop_draft(&mut self, chat_id: &ChatId) {
        if self.chat_drafts.remove(chat_id) {
            self.drafts_dirty = true;
        }
    }

    pub(super) fn drop_all_drafts(&mut self) {
        self.drafts_dirty |= !self.chat_drafts.0.is_empty();
        self.chat_drafts = ChatDrafts::default();
        self.composer.clear();
    }

    pub(super) fn take_draft_save(&mut self) -> Option<Task<Message>> {
        if !std::mem::take(&mut self.drafts_dirty)
            || !matches!(self.config.demo_mode, DemoMode::Live)
        {
            return None;
        }
        let drafts = self.chat_drafts.clone();
        let dir = self.config.data_dir.clone();
        Some(
            Task::future(async move {
                let saved = tokio::task::spawn_blocking(move || drafts.save(&dir)).await;
                if let Ok(Err(e)) = saved {
                    log::warn!("{e}");
                }
            })
            .discard(),
        )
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
