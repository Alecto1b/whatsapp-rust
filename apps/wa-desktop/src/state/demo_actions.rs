use super::{AppState, sort_chats};
use crate::backend::api::FeatureCommand;
use crate::model::{
    BackendCommand, ChatId, MessageContent, ReceiptStatus, UiMessage, avatar_color_index_for,
};
use std::sync::Arc;

impl AppState {
    pub(super) fn send_feature(&self, command: FeatureCommand) {
        self.send_backend(BackendCommand::Feature(Box::new(command)));
    }

    /// A command that adds a message to each of `targets`.
    pub(super) fn send_new_message(&mut self, targets: &[ChatId], command: FeatureCommand) {
        let reload = self.show_latest_for(targets);
        self.send_feature(command);
        self.reload_latest(reload);
    }

    /// Appends a message from this account to the demo store and the open chat.
    pub(super) fn deliver_demo(
        &mut self,
        chat_id: ChatId,
        content: MessageContent,
        is_forwarded: bool,
    ) -> Option<Arc<str>> {
        let (sender_jid, sender_name) = self.self_sender();
        let store = self.demo_store.as_mut()?;
        let message = UiMessage {
            id: store.next_message_id(),
            chat_id: chat_id.clone(),
            sender_color_idx: avatar_color_index_for(sender_jid.as_ref()),
            sender_jid,
            sender_name,
            from_me: true,
            timestamp: wacore::time::now_secs(),
            content,
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded,
            quoted: None,
            reactions: Vec::new(),
        };
        let message_id = Arc::clone(&message.id);
        store
            .messages_by_chat
            .entry(chat_id.clone())
            .or_default()
            .push(message.clone());
        if self.active_chat_id.as_ref() == Some(&chat_id) {
            self.return_to_latest();
            self.with_chat_window(|win| {
                win.upsert_message(message);
            });
        }
        self.sync_demo_chat_summary_from_tail(&chat_id);
        sort_chats(&mut self.chats);
        Some(message_id)
    }

    /// Applies a new body to a message wherever it is held locally.
    pub(super) fn patch_content(
        &mut self,
        chat_id: &ChatId,
        message_id: &str,
        content: &MessageContent,
    ) {
        let patched = self
            .messages
            .iter_mut()
            .filter(|m| &m.chat_id == chat_id && m.id.as_ref() == message_id);
        for message in patched {
            message.content = content.clone();
        }
        if let Some(store) = &mut self.demo_store
            && let Some(list) = store.messages_by_chat.get_mut(chat_id)
            && let Some(message) = list.iter_mut().find(|m| m.id.as_ref() == message_id)
        {
            message.content = content.clone();
            self.sync_demo_chat_summary_from_tail(chat_id);
            self.sync_demo_starred();
        }
    }

    pub(super) fn apply_edit(&mut self, chat_id: ChatId, message_id: Arc<str>, text: String) {
        self.with_chat_window(|win| {
            win.patch_edit(&chat_id, message_id.as_ref(), text.clone());
        });
        let Some(store) = &mut self.demo_store else {
            self.send_backend(BackendCommand::EditMessage {
                chat_id,
                message_id,
                new_text: text,
            });
            return;
        };
        if let Some(list) = store.messages_by_chat.get_mut(&chat_id)
            && let Some(msg) = list.iter_mut().find(|m| m.id == message_id)
        {
            match &mut msg.content {
                MessageContent::Text(body) => *body = text,
                MessageContent::Media { caption, .. } => *caption = Some(text),
                _ => {}
            }
            msg.is_edited = true;
        }
        self.sync_demo_chat_summary_from_tail(&chat_id);
        self.sync_demo_starred();
    }
}
