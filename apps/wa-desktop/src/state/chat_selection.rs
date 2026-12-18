//! Selecting several chats in the list and acting on them together
//! (`WAWebConsumerMultiSelectBarOverflowMenu`).

use super::AppState;
use super::chats::LibraryDialog;
use super::mute::{MuteDialog, MuteDuration, MuteTarget};
use crate::model::{BackendCommand, BulkChatAction, ChatId, ChatMute, ChatSummary, NavTab, Popup};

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
}

/// What the menu offers for the selected chats. Each flag is the direction on offer, so a
/// mixed selection moves towards read, muted and archived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulkOffer {
    pub mark_read: bool,
    pub mute: bool,
    pub archive: bool,
}

impl BulkOffer {
    pub fn for_chats(chats: &[&ChatSummary], now_secs: i64) -> Self {
        Self {
            mark_read: chats.iter().any(|chat| chat.unread_count > 0),
            mute: chats.iter().any(|chat| !chat.is_muted_at(now_secs)),
            archive: chats.iter().any(|chat| !chat.is_archived),
        }
    }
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
                chat.can_bulk_edit() && (ticked || listed.iter().any(|shown| shown.id == chat.id))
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
                self.submit_selection(chat_ids, BulkChatAction::SetRead(read));
            }
            ChatSelectionAction::Mute => {
                let chat_ids = self.selected_where(|_| true);
                if !chat_ids.is_empty() {
                    self.library.dialog = Some(LibraryDialog::Mute(MuteDialog {
                        target: MuteTarget::Selection(chat_ids.into()),
                        duration: MuteDuration::EightHours,
                    }));
                }
            }
            ChatSelectionAction::Unmute => {
                let now = wacore::time::now_secs();
                let chat_ids = self.selected_where(|chat| chat.is_muted_at(now));
                self.submit_selection(chat_ids, BulkChatAction::Mute(ChatMute::Off));
            }
            ChatSelectionAction::SetArchived(archived) => {
                let chat_ids = self.selected_where(|chat| chat.is_archived != archived);
                self.submit_selection(chat_ids, BulkChatAction::SetArchived(archived));
            }
        }
    }

    /// Only the demo applies local changes immediately. Live rows and active
    /// chat details follow backend events, including individual failures.
    fn submit_selection(&mut self, chat_ids: Vec<ChatId>, action: BulkChatAction) {
        if chat_ids.is_empty() {
            return;
        }
        if self.is_demo_mode() {
            for id in chat_ids {
                match action {
                    BulkChatAction::SetRead(_) => self.handle_toggle_mark_unread(id),
                    BulkChatAction::SetArchived(_) => self.handle_toggle_archive_chat(id),
                    BulkChatAction::Mute(mute) => self.apply_mute(id, mute),
                }
            }
        } else {
            let Some((owner, _, _)) = self.self_identity() else {
                return;
            };
            let command = BackendCommand::BulkChats {
                owner: owner.into(),
                chat_ids,
                action,
            };
            if !self
                .backend
                .as_ref()
                .is_some_and(|backend| backend.try_send(command))
            {
                self.toast_error = Some("Couldn't send the chat changes. Try again.".into());
                return;
            }
        }
        self.end_chat_selection();
    }

    pub(super) fn mute_selection(&mut self, listed: &[ChatId], mute: ChatMute) {
        if self
            .chat_selection
            .as_ref()
            .is_some_and(|s| s.ids == listed)
        {
            self.submit_selection(listed.to_vec(), BulkChatAction::Mute(mute));
        }
    }

    fn toggle_chat_selected(&mut self, chat_id: ChatId) {
        let selectable = self
            .visible_chats()
            .into_iter()
            .any(|chat| chat.id == chat_id && chat.can_bulk_edit());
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
        if self.nav_tab != NavTab::Chats || self.self_identity().is_none() {
            self.end_chat_selection();
            return;
        }
        if let Some(selection) = &mut self.chat_selection {
            let chats = &self.chats;
            selection.ids.retain(|id| {
                chats
                    .iter()
                    .any(|chat| &chat.id == id && chat.can_bulk_edit())
            });
            if selection.ids.is_empty() {
                self.close_selection_menu();
            }
        }
        if let Some(LibraryDialog::Mute(MuteDialog {
            target: MuteTarget::Selection(ids),
            ..
        })) = &self.library.dialog
            && self
                .chat_selection
                .as_ref()
                .is_none_or(|s| s.ids != ids.as_ref())
        {
            self.library.dialog = None;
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
