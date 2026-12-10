use super::{AppState, Message};
use crate::model::{ChatId, ChatSummary, PresenceState, QuotedMessage};
use iced::Task;
use std::sync::Arc;

/// A one-to-one chat opened before it has any messages, which WhatsApp Web lists only after a send.
pub(crate) fn unlisted_chat(id: ChatId, title: Arc<str>) -> ChatSummary {
    ChatSummary {
        id,
        title,
        is_group: false,
        is_archived: false,
        is_pinned: false,
        is_muted: false,
        mute_until_ts: None,
        is_favorite: false,
        is_locked: false,
        unread_count: 0,
        last_message_preview: String::new(),
        last_message_ts: 0,
        last_message_from_me: false,
        last_message_receipt: None,
        last_message_media_tag: None,
        presence: PresenceState::Unknown,
        avatar_path: None,
        avatar_id: None,
        identity: Default::default(),
    }
}

impl AppState {
    pub(super) fn open_chat_with(&mut self, person: ChatId, title: Arc<str>) -> Task<Message> {
        let chat_id = self.chat_of_person(person);
        self.unlisted_chat = (!self.chat_lock.holds(&chat_id)
            && !self.chats.iter().any(|chat| chat.id == chat_id))
        .then(|| unlisted_chat(chat_id.clone(), title));
        self.update(Message::SelectChat(chat_id))
    }

    pub(super) fn reply_privately(&mut self, quoted: QuotedMessage) -> Task<Message> {
        let Some(sender) = quoted.sender_jid.clone() else {
            return Task::none();
        };
        let person = ChatId::new(sender);
        let sealed = self.chat_lock.seals(&self.chat_of_person(person.clone()));
        let opened = self.open_chat_with(person, Arc::clone(&quoted.sender_name));
        if sealed {
            return opened;
        }
        let reply = self.update(Message::StartReply(quoted));
        Task::batch([opened, reply])
    }

    pub(super) fn unlisted_active_chat(&self) -> Option<&ChatSummary> {
        let active = self.active_chat_id.as_ref()?;
        self.unlisted_chat
            .as_ref()
            .filter(|chat| &chat.id == active)
    }

    /// Sending the first message lists an opened chat until the backend sends the real row.
    pub(super) fn list_unlisted_chat(&mut self, sent_to: &ChatId) {
        if self.active_chat_id.as_ref() != Some(sent_to)
            || self
                .unlisted_chat
                .as_ref()
                .is_none_or(|chat| &chat.id != sent_to)
        {
            return;
        }
        let Some(chat) = self.unlisted_chat.take() else {
            return;
        };
        if self.chats.iter().any(|listed| listed.id == chat.id) {
            return;
        }
        self.chats.push(chat);
    }
}

#[cfg(test)]
#[path = "open_chat_tests.rs"]
mod tests;
