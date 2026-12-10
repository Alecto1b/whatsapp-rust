//! Selecting several chats in the list and acting on them together
//! (`WAWebConsumerMultiSelectBarOverflowMenu`).

use super::AppState;
use super::chats::LibraryDialog;
use super::mute::{MuteDialog, MuteDuration, MuteTarget};
use crate::model::{
    BackendCommand, BulkChatAction, ChatId, ChatMute, ChatSummary, Confirmation, NavTab, Popup,
};

/// The ticked chats, in the order they were picked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatSelection {
    ids: Vec<ChatId>,
}

impl ChatSelection {
    pub fn contains(&self, chat_id: &ChatId) -> bool {
        self.ids.contains(chat_id)
    }
}

#[derive(Debug, Clone)]
pub enum ChatSelectionAction {
    Start,
    Toggle(ChatId),
    Cancel,
    SetRead(bool),
    Mute,
    Unmute,
    SetArchived(bool),
    RequestDelete,
    Delete(Vec<ChatId>),
}

/// What the menu offers for the selected chats. Each flag is the direction on offer, so a
/// mixed selection moves towards read, muted and archived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkOffer {
    pub mark_read: bool,
    pub mute: bool,
    pub archive: bool,
    pub delete: bool,
}

impl BulkOffer {
    pub fn for_chats(chats: &[&ChatSummary], now_secs: i64) -> Self {
        Self {
            mark_read: chats.iter().any(|chat| chat.unread_count > 0),
            mute: chats.iter().any(|chat| !chat.is_muted_at(now_secs)),
            archive: chats.iter().any(|chat| !chat.is_archived),
            delete: !chats.is_empty() && chats.iter().all(|chat| can_delete(chat)),
        }
    }
}

/// A group has to be left before it can be deleted, and the chat list does not say which
/// groups were left.
fn can_delete(chat: &ChatSummary) -> bool {
    !chat.is_group && !chat.id.is_group() && !chat.id.is_newsletter()
}

impl AppState {
    pub fn selected_chats(&self) -> Vec<&ChatSummary> {
        self.chat_selection
            .iter()
            .flat_map(|selection| &selection.ids)
            .filter_map(|id| self.chats.iter().find(|chat| &chat.id == id))
            .collect()
    }

    /// The rows while selecting: what the list shows, plus any ticked chat that has since
    /// left it, so no action reaches a chat that is not on screen. Locked chats are left out.
    pub fn selectable_chats(&self) -> Vec<&ChatSummary> {
        let listed = self.visible_chats();
        self.chats
            .iter()
            .filter(|chat| {
                let ticked = self
                    .chat_selection
                    .as_ref()
                    .is_some_and(|selection| selection.contains(&chat.id));
                !chat.is_locked && (ticked || listed.iter().any(|shown| shown.id == chat.id))
            })
            .collect()
    }

    fn selected_where(&self, keep: impl Fn(&ChatSummary) -> bool) -> Vec<ChatId> {
        self.selected_chats()
            .into_iter()
            .filter(|chat| keep(chat))
            .map(|chat| chat.id.clone())
            .collect()
    }

    /// What a dialog listed when it opened, minus anything no longer ticked.
    fn still_selected(&self, listed: Vec<ChatId>) -> Vec<ChatId> {
        listed
            .into_iter()
            .filter(|id| {
                self.chat_selection
                    .as_ref()
                    .is_some_and(|selection| selection.contains(id))
            })
            .collect()
    }

    pub(super) fn handle_chat_selection(&mut self, action: ChatSelectionAction) {
        match action {
            ChatSelectionAction::Start => {
                self.popup = Popup::None;
                self.chat_selection = Some(ChatSelection::default());
            }
            ChatSelectionAction::Toggle(chat_id) => self.toggle_chat_selected(chat_id),
            ChatSelectionAction::Cancel => self.end_chat_selection(),
            ChatSelectionAction::SetRead(read) => {
                let chat_ids = self.selected_where(|chat| (chat.unread_count > 0) == read);
                for chat_id in &chat_ids {
                    self.apply_toggle_unread(chat_id);
                }
                self.send_bulk(chat_ids, BulkChatAction::SetRead(read));
                self.end_chat_selection();
            }
            ChatSelectionAction::Mute => {
                let chat_ids = self.selected_where(|_| true);
                if !chat_ids.is_empty() {
                    self.library.dialog = Some(LibraryDialog::Mute(MuteDialog {
                        target: MuteTarget::Selection(chat_ids),
                        duration: MuteDuration::EightHours,
                    }));
                }
            }
            ChatSelectionAction::Unmute => {
                let now = wacore::time::now_secs();
                for chat_id in self.selected_where(|chat| chat.is_muted_at(now)) {
                    self.apply_mute(chat_id, ChatMute::Off);
                }
                self.end_chat_selection();
            }
            ChatSelectionAction::SetArchived(archived) => {
                let chat_ids = self.selected_where(|chat| chat.is_archived != archived);
                for chat_id in &chat_ids {
                    self.apply_toggle_archive(chat_id);
                }
                self.send_bulk(chat_ids, BulkChatAction::SetArchived(archived));
                self.end_chat_selection();
            }
            ChatSelectionAction::RequestDelete => {
                if BulkOffer::for_chats(&self.selected_chats(), wacore::time::now_secs()).delete {
                    self.confirm = Some(Confirmation::DeleteChats(self.selected_where(|_| true)));
                }
            }
            ChatSelectionAction::Delete(listed) => {
                let chat_ids = self.still_selected(listed);
                for chat_id in &chat_ids {
                    self.apply_delete_chat(chat_id);
                }
                self.send_bulk(chat_ids, BulkChatAction::Delete);
                self.end_chat_selection();
            }
        }
    }

    /// One command for the whole selection, so the list is reloaded once.
    fn send_bulk(&mut self, chat_ids: Vec<ChatId>, action: BulkChatAction) {
        if !chat_ids.is_empty() && !self.is_demo_mode() {
            self.send_backend(BackendCommand::BulkChats { chat_ids, action });
        }
    }

    pub(super) fn mute_selection(&mut self, listed: Vec<ChatId>, mute: ChatMute) {
        for chat_id in self.still_selected(listed) {
            self.apply_mute(chat_id, mute);
        }
        self.end_chat_selection();
    }

    fn toggle_chat_selected(&mut self, chat_id: ChatId) {
        let selectable = self
            .chats
            .iter()
            .any(|chat| chat.id == chat_id && !chat.is_locked);
        let Some(selection) = &mut self.chat_selection else {
            return;
        };
        if selection.contains(&chat_id) {
            selection.ids.retain(|id| *id != chat_id);
        } else if selectable {
            selection.ids.push(chat_id);
        }
    }

    pub(super) fn end_chat_selection(&mut self) {
        self.chat_selection = None;
        self.close_selection_menu();
        if matches!(self.confirm, Some(Confirmation::DeleteChats(_))) {
            self.confirm = None;
        }
        if matches!(
            &self.library.dialog,
            Some(LibraryDialog::Mute(MuteDialog {
                target: MuteTarget::Selection(_),
                ..
            }))
        ) {
            self.library.dialog = None;
        }
    }

    /// Runs after every message. The bar only exists over the chat list, and a chat that was
    /// deleted or locked must not come back already ticked.
    pub(super) fn settle_chat_selection(&mut self) {
        if self.chat_selection.is_none() {
            return;
        }
        if self.nav_tab != NavTab::Chats {
            self.end_chat_selection();
            return;
        }
        if let Some(selection) = &mut self.chat_selection {
            let chats = &self.chats;
            selection
                .ids
                .retain(|id| chats.iter().any(|chat| &chat.id == id && !chat.is_locked));
            if selection.ids.is_empty() {
                self.close_selection_menu();
            }
        }
    }

    fn close_selection_menu(&mut self) {
        if self.popup == Popup::SelectionMenu {
            self.popup = Popup::None;
        }
    }

    /// Selected chats that a reloaded page left out, because they no longer match its filter
    /// or fell past its size limit. They stay selected, so the actions still reach them.
    pub(super) fn selected_chats_outside(&self, page: &[ChatSummary]) -> Vec<ChatSummary> {
        self.selected_chats()
            .into_iter()
            .filter(|selected| page.iter().all(|chat| chat.id != selected.id))
            .cloned()
            .collect()
    }

    /// WhatsApp Web drops the selection on a window resize, unless a dialog or menu is above.
    pub(super) fn resize_chat_selection(&mut self, width: f32, height: f32) {
        if (width, height) != (self.window_width, self.window_height) && !self.has_modal() {
            self.end_chat_selection();
        }
    }
}

#[cfg(test)]
#[path = "chat_selection_tests.rs"]
mod tests;
