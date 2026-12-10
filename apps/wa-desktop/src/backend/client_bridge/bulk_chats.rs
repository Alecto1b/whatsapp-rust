//! Deleting, archiving and marking chats, one or many at a time. Every chat is tried before
//! anything is reported, so the list reloads once and the failures share one message.

use super::BridgeContext;
use crate::model::{AppError, BackendEvent, BulkChatAction, ChatId};
use futures::stream::{self, StreamExt};
use wacore_binary::Jid;

impl BridgeContext {
    pub(super) async fn apply_to_chats(&self, chat_ids: Vec<ChatId>, action: BulkChatAction) {
        let outcomes: Vec<(ChatId, Result<(), String>)> = stream::iter(chat_ids)
            .then(|chat_id| async move {
                let outcome = self.apply_to_chat(&chat_id, action).await;
                (chat_id, outcome)
            })
            .collect()
            .await;
        for (chat_id, outcome) in &outcomes {
            if action == BulkChatAction::Delete && outcome.is_ok() {
                self.emit(BackendEvent::ChatRemoved(chat_id.clone()));
            } else {
                self.emit_chat_upserted(chat_id).await;
            }
        }
        // Also after a failure, which has to bring the chat back.
        self.emit_current_chats_page().await;
        if let Some(error) = summary(action, &outcomes) {
            self.emit_error(error);
        }
    }

    async fn apply_to_chat(&self, chat_id: &ChatId, action: BulkChatAction) -> Result<(), String> {
        match action {
            BulkChatAction::Delete => self.delete_one_chat(chat_id).await,
            BulkChatAction::SetArchived(archived) => self.archive_one_chat(chat_id, archived).await,
            BulkChatAction::SetRead(true) => self.sync_chat_read(chat_id).await,
            BulkChatAction::SetRead(false) => self
                .sync_chat_unread(chat_id)
                .await
                .map_err(|err| err.to_string()),
        }
    }

    async fn delete_one_chat(&self, chat_id: &ChatId) -> Result<(), String> {
        if let Some(client) = &self.client
            && let Ok(jid) = chat_id.as_str().parse::<Jid>()
        {
            client
                .chat_actions()
                .delete_chat(&jid, false, None)
                .await
                .map_err(|err| err.to_string())?;
        }
        let key = chat_id.clone();
        self.with_store(move |store| store.delete_chat(&key))
            .await
            .map_err(|err| err.to_string())?;
        self.media_cache.clear_chat_previews(Some(chat_id));
        Ok(())
    }

    async fn archive_one_chat(&self, chat_id: &ChatId, archived: bool) -> Result<(), String> {
        if let Some(client) = &self.client
            && let Ok(jid) = chat_id.as_str().parse::<Jid>()
        {
            let actions = client.chat_actions();
            let result = if archived {
                actions.archive_chat(&jid, None).await
            } else {
                actions.unarchive_chat(&jid, None).await
            };
            result.map_err(|err| err.to_string())?;
        }
        let key = chat_id.clone();
        self.with_store(move |store| store.update_chat_archive(&key, archived))
            .await
            .map_err(|err| err.to_string())
    }
}

fn summary(action: BulkChatAction, outcomes: &[(ChatId, Result<(), String>)]) -> Option<AppError> {
    let reasons: Vec<&String> = outcomes
        .iter()
        .filter_map(|(_, outcome)| outcome.as_ref().err())
        .collect();
    let first = reasons.first()?;
    let verb = match action {
        BulkChatAction::Delete => "delete chat",
        BulkChatAction::SetArchived(_) => "archive chat",
        BulkChatAction::SetRead(true) => "mark chat read",
        BulkChatAction::SetRead(false) => "mark chat unread",
    };
    Some(AppError::Protocol(match outcomes.len() {
        1 => format!("{verb}: {first}"),
        total => format!("{verb}: {} of {total} failed, {first}", reasons.len()),
    }))
}

#[cfg(test)]
#[path = "bulk_chats_tests.rs"]
mod tests;
