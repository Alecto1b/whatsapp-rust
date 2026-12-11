use super::BridgeContext;
use crate::model::{ACTIVE_MESSAGE_WINDOW_LIMIT, BackendEvent, ChatId};
use std::sync::Arc;

impl BridgeContext {
    /// Returns whether the store dropped the messages.
    pub(super) async fn clear_cached_chat(
        &mut self,
        chat_id: &ChatId,
        delete_starred: bool,
    ) -> bool {
        let cleared = chat_id.clone();
        if let Err(err) = self
            .with_store(move |store| store.clear_chat(&cleared, delete_starred))
            .await
        {
            self.emit_error(err);
            return false;
        }
        self.media_cache.clear_chat_previews(Some(chat_id));
        self.emit(BackendEvent::ChatCleared(chat_id.clone()));
        true
    }

    /// Another device's clear, which can keep the starred messages here.
    pub(super) async fn apply_remote_clear(&mut self, chat_id: ChatId, delete_starred: bool) {
        if !self.clear_cached_chat(&chat_id, delete_starred).await {
            return;
        }
        let kept = chat_id.clone();
        match self
            .with_store(move |store| store.query_messages(&kept, None, ACTIVE_MESSAGE_WINDOW_LIMIT))
            .await
        {
            Ok((messages, has_more_local)) => self.emit(BackendEvent::MessagesLoaded {
                chat_id: chat_id.clone(),
                messages,
                has_more_local,
                before_ts: None,
            }),
            Err(err) => self.emit_error(err),
        }
        self.emit_chat_upserted(&chat_id).await;
    }

    pub(super) async fn delete_cached_message(&self, chat_id: ChatId, message_id: Arc<str>) {
        let (chat, message) = (chat_id.clone(), Arc::clone(&message_id));
        match self
            .with_store(move |store| store.delete_message(&chat, &message))
            .await
        {
            Ok(_) => self.emit(BackendEvent::MessageRemoved {
                chat_id: chat_id.clone(),
                message_id,
            }),
            Err(err) => self.emit_error(err),
        }
        self.emit_chat_upserted(&chat_id).await;
    }
}

#[cfg(test)]
#[path = "removals_tests.rs"]
mod tests;
