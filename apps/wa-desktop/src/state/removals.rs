//! Keeps what is on screen in step with the messages the store has dropped.

use super::AppState;
use crate::model::{ChatId, UiMessage};
use crate::state::chat_window::ChatWindow;

impl AppState {
    pub(super) fn drop_chat_messages(&mut self, chat_id: &ChatId) {
        self.warm.remove(chat_id);
        self.drop_from_viewer(|msg| &msg.chat_id == chat_id);
        if self.active_chat_id.as_ref() != Some(chat_id) {
            return;
        }
        self.abandon_history();
        self.with_chat_window(ChatWindow::clear);
        self.search_in_chat_results.clear();
        self.selection = None;
    }

    pub(super) fn drop_message(&mut self, chat_id: &ChatId, message_id: &str) {
        if let Some(kept) = self.warm.get_mut(chat_id) {
            kept.remove_message(chat_id, message_id);
        }
        self.drop_from_viewer(|msg| &msg.chat_id == chat_id && msg.id.as_ref() == message_id);
        if self.active_chat_id.as_ref() != Some(chat_id) {
            return;
        }
        self.with_chat_window(|win| win.remove_message(chat_id, message_id));
        self.search_in_chat_results
            .retain(|msg| msg.id.as_ref() != message_id);
        if let Some(selection) = &mut self.selection {
            selection.ids.retain(|id| id.as_ref() != message_id);
        }
    }

    fn drop_from_viewer(&mut self, gone: impl Fn(&UiMessage) -> bool) {
        self.media_viewer = self
            .media_viewer
            .take()
            .and_then(|viewer| viewer.without(gone));
    }
}

#[cfg(test)]
impl AppState {
    /// Leaves the demo dataset behind, so everything goes through `backend`.
    pub(crate) fn go_live(&mut self, backend: crate::backend::BackendHandle) {
        self.config.demo_mode = crate::model::DemoMode::Live;
        self.demo_store = None;
        self.backend = Some(backend);
    }
}
