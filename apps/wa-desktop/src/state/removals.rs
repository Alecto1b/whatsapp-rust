//! Keeps what is on screen in step with the messages the store has dropped.

use super::AppState;
use super::chat_window::ChatWindow;
use crate::model::{ChatId, ClearScope, StarredMessageItem, UiMessage};

impl AppState {
    pub(super) fn drop_chat_messages(&mut self, chat_id: &ChatId, scope: ClearScope) {
        if let Some(kept) = self.warm.get_mut(chat_id) {
            kept.drop_cleared(scope);
        }
        self.drop_from_viewer(|msg| &msg.chat_id == chat_id && scope.takes(msg));
        if let Some(index) = &mut self.library.media_index
            && &index.chat_id == chat_id
        {
            index.media.retain(|msg| !scope.takes(msg));
            index.docs.retain(|msg| !scope.takes(msg));
            index.links.retain(|link| link.timestamp > scope.through);
        }
        if self.active_chat_id.as_ref() != Some(chat_id) {
            return;
        }
        self.abandon_history();
        self.with_chat_window(|win| win.drop_cleared(scope));
        self.search_in_chat_results.retain(|msg| !scope.takes(msg));
        let shown = &self.messages;
        if let Some(selection) = &mut self.selection {
            selection
                .ids
                .retain(|id| shown.iter().any(|msg| &msg.id == id));
        }
        self.selection = self.selection.take().filter(|s| !s.ids.is_empty());
        self.settle_cleared_timeline();
    }

    /// The store has cleared the chat, and a page of what it kept may follow.
    pub(super) fn handle_chat_cleared(&mut self, chat_id: &ChatId, scope: ClearScope) {
        self.drop_chat_messages(chat_id, scope);
        self.drop_starred(|item| &item.chat_id == chat_id && scope.takes(&item.message));
        if self.active_chat_id.as_ref() == Some(chat_id) {
            self.expect_latest_reload();
        }
        if self
            .library
            .media_index
            .as_ref()
            .is_some_and(|index| &index.chat_id == chat_id)
        {
            self.load_media_index(chat_id.clone());
        }
    }

    /// A send queued behind the removal brings the chat back, so a window still
    /// showing one stays.
    pub(super) fn handle_chat_removed(&mut self, chat_id: &ChatId) {
        if self.holds_unsent(chat_id) {
            return;
        }
        if self.active_chat_id.as_ref() == Some(chat_id) {
            self.handle_close_active_chat();
        }
        self.forget_attach_preview(chat_id);
        self.drop_draft(chat_id);
        self.chats.retain(|c| &c.id != chat_id);
        self.warm.remove(chat_id);
        self.drop_starred(|item| &item.chat_id == chat_id);
        self.recompute_chat_counters();
        self.refresh_local_memory_stats();
    }

    fn holds_unsent(&self, chat_id: &ChatId) -> bool {
        let shown = if self.active_chat_id.as_ref() == Some(chat_id) {
            self.messages.as_slice()
        } else {
            &[]
        };
        let kept = self
            .warm
            .get(chat_id)
            .map(ChatWindow::messages)
            .unwrap_or_default();
        shown.iter().chain(kept).any(UiMessage::is_unsent)
    }

    pub(super) fn drop_message(&mut self, chat_id: &ChatId, message_id: &str) {
        let gone = |msg: &UiMessage| &msg.chat_id == chat_id && msg.id.as_ref() == message_id;
        if let Some(kept) = self.warm.get_mut(chat_id) {
            kept.remove_message(chat_id, message_id);
        }
        self.drop_from_viewer(gone);
        self.drop_starred(|item| gone(&item.message));
        if let Some(index) = &mut self.library.media_index
            && &index.chat_id == chat_id
        {
            index.media.retain(|msg| !gone(msg));
            index.docs.retain(|msg| !gone(msg));
            index
                .links
                .retain(|link| link.message_id.as_ref() != message_id);
        }
        if self.active_chat_id.as_ref() != Some(chat_id) {
            return;
        }
        self.with_chat_window(|win| win.remove_message(chat_id, message_id));
        self.search_in_chat_results.retain(|msg| !gone(msg));
        if let Some(selection) = &mut self.selection {
            selection.ids.retain(|id| id.as_ref() != message_id);
            selection.confirm_delete &= !selection.ids.is_empty();
        }
    }

    pub(super) fn drop_starred(&mut self, gone: impl Fn(&StarredMessageItem) -> bool) {
        self.starred_messages.retain(|item| !gone(item));
    }

    fn drop_from_viewer(&mut self, gone: impl Fn(&UiMessage) -> bool) {
        self.media_viewer = self
            .media_viewer
            .take()
            .and_then(|viewer| viewer.without(gone));
    }

    fn settle_cleared_timeline(&mut self) {
        let shown = &self.messages;
        self.pending_reads = self
            .pending_reads
            .retaining(|id| shown.iter().any(|msg| &msg.id == id));
        self.unread_divider = None;
        self.scrolled_from_bottom = 0.0;
        self.timeline_snap_pending = true;
        self.forget_timeline_rows();
        self.flush_pending_reads();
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
