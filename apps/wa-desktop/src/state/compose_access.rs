//! Whether the active group lets this account write, as WhatsApp Web's
//! `useWAWebConversationPanelCanCompose` decides before it shows the composer.

use super::chats::LibraryDialog;
use super::{AppState, Message};
use crate::backend::api::GroupControls;
use crate::model::ChatId;
use iced::Task;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeBlock {
    AdminsOnly,
    NotAMember,
}

impl AppState {
    pub fn compose_block(&self) -> Option<ComposeBlock> {
        self.compose_block_in(self.active_chat_id.as_ref()?)
    }

    pub(super) fn compose_block_in(&self, chat_id: &ChatId) -> Option<ComposeBlock> {
        if !chat_id.is_group() {
            return None;
        }
        let controls = self.known_group_controls(chat_id)?;
        if controls.me.is_none() {
            return Some(ComposeBlock::NotAMember);
        }
        (controls.announce && !controls.i_am_admin).then_some(ComposeBlock::AdminsOnly)
    }

    /// Only what the group's metadata said; before it arrives the composer stays open and
    /// the server decides, rather than locking out a member on a guess.
    fn known_group_controls(&self, chat_id: &ChatId) -> Option<GroupControls> {
        if self.demo_store.is_none() {
            return self.groups.controls.get(chat_id).cloned();
        }
        self.active_details
            .as_ref()
            .filter(|details| &details.chat_id == chat_id)
            .map(|details| self.group_controls(details))
    }

    /// The active group's admins other than this account, named as the chat list names them.
    pub fn group_admins(&self) -> Vec<(ChatId, Arc<str>)> {
        let Some(details) = self
            .active_details
            .as_ref()
            .filter(|details| Some(&details.chat_id) == self.active_chat_id.as_ref())
        else {
            return Vec::new();
        };
        let me = self.group_controls(details).me;
        details
            .participants
            .iter()
            .filter(|member| member.is_admin && Some(&member.jid) != me.as_ref())
            .map(|member| {
                let chat_id = ChatId::new(member.jid.to_string());
                let name = self
                    .chats
                    .iter()
                    .find(|chat| chat.id == self.chat_of_person(chat_id.clone()))
                    .map_or_else(
                        || Arc::clone(&member.display_name),
                        |chat| Arc::clone(&chat.title),
                    );
                (chat_id, name)
            })
            .collect()
    }

    /// WA Web's `handleMsgAdmin`: straight to the chat of a lone admin, else a picker.
    pub(super) fn message_admin(&mut self) -> Task<Message> {
        let admins = self.group_admins();
        match admins.as_slice() {
            [] => Task::none(),
            [(admin, name)] => self.open_chat_with(admin.clone(), Arc::clone(name)),
            _ => {
                self.library.dialog = Some(LibraryDialog::MessageAdmin);
                Task::none()
            }
        }
    }
}

#[cfg(test)]
#[path = "compose_access_tests.rs"]
mod tests;
