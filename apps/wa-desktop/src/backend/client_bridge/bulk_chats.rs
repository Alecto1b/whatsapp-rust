//! Non-destructive chat changes. Queue one request and refresh the list once.
//! The SDK owns the linked-device mutation; never mark a failed sync as saved.

use super::BridgeContext;
use super::dispatch::{parse_jid, protocol_failed};
use crate::backend::store::{ArchiveRevision, UiCacheStore};
use crate::model::{AppError, BulkChatAction, ChatId, ChatMute};
use std::collections::HashSet;

impl BridgeContext {
    pub(super) async fn apply_to_chats(
        &self,
        owner: &str,
        chat_ids: Vec<ChatId>,
        action: BulkChatAction,
    ) {
        if !self.bulk_session_ready(owner) {
            self.emit_error(account_changed());
            return;
        }
        if let Err(error) = self.validate_bulk_selection(chat_ids.clone()).await {
            self.emit_error(error);
            self.emit_current_chats_page().await;
            return;
        }
        let mut outcomes = Vec::with_capacity(chat_ids.len());
        for id in chat_ids {
            let outcome = self.apply_to_chat(owner, &id, action).await;
            if outcome.is_ok() {
                self.emit_chat_upserted(&id).await;
            }
            outcomes.push(outcome);
        }
        if self.bulk_session_ready(owner) {
            self.emit_current_chats_page().await;
        }
        if let Some(error) = summary(action, &outcomes) {
            self.emit_error(error);
        }
    }

    fn bulk_session_ready(&self, owner: &str) -> bool {
        self.client
            .as_ref()
            .is_some_and(|client| client.is_session_ready())
            && self.own_jid_string().as_deref() == Some(owner)
    }

    async fn validate_bulk_selection(&self, ids: Vec<ChatId>) -> Result<(), AppError> {
        self.with_store(move |store| {
            let mut seen = HashSet::new();
            if ids.is_empty() {
                return Err(scope_changed());
            }
            for id in &ids {
                if !seen.insert(id) {
                    return Err(scope_changed());
                }
                ensure_editable(store, id)?;
                parse_jid(id)?;
            }
            Ok(())
        })
        .await
    }

    async fn apply_to_chat(
        &self,
        owner: &str,
        id: &ChatId,
        action: BulkChatAction,
    ) -> Result<(), AppError> {
        if !self.bulk_session_ready(owner) {
            return Err(account_changed());
        }
        let revision = ArchiveRevision::synced(wacore::time::now_millis(), false);
        let key = id.clone();
        let prepared = self
            .with_store(move |store| prepare_change(store, &key, action, revision))
            .await?;
        if !self.bulk_session_ready(owner) {
            return Err(account_changed());
        }
        let client = self.connected()?;
        let jid = parse_jid(id)?;
        let actions = client.chat_actions();
        match action {
            BulkChatAction::SetRead(read) => actions.mark_chat_as_read(&jid, read, None).await,
            BulkChatAction::SetArchived(true) => actions.archive_chat(&jid, None).await,
            BulkChatAction::SetArchived(false) => actions.unarchive_chat(&jid, None).await,
            BulkChatAction::Mute(ChatMute::Off) => actions.unmute_chat(&jid).await,
            BulkChatAction::Mute(ChatMute::Always) => actions.mute_chat(&jid).await,
            BulkChatAction::Mute(ChatMute::Until { epoch_ms }) => {
                actions.mute_chat_until(&jid, epoch_ms).await
            }
        }
        .map_err(protocol_failed)?;
        if !self.bulk_session_ready(owner) {
            return Err(account_changed());
        }
        let key = id.clone();
        self.with_store(move |store| save_change(store, &key, prepared))
            .await
    }
}

enum LocalChange {
    Read(bool),
    Archive {
        archived: bool,
        cutoff: Option<i64>,
        revision: ArchiveRevision,
    },
    Mute(ChatMute),
}

fn ensure_editable(store: &UiCacheStore, id: &ChatId) -> Result<(), AppError> {
    if store
        .get_chat_summary(id)?
        .is_some_and(|chat| chat.can_bulk_edit())
    {
        Ok(())
    } else {
        Err(scope_changed())
    }
}

fn prepare_change(
    store: &UiCacheStore,
    id: &ChatId,
    action: BulkChatAction,
    revision: ArchiveRevision,
) -> Result<LocalChange, AppError> {
    ensure_editable(store, id)?;
    Ok(match action {
        BulkChatAction::SetRead(read) => LocalChange::Read(read),
        BulkChatAction::SetArchived(archived) => LocalChange::Archive {
            archived,
            // Capture before the request so a message arriving in flight is still new.
            cutoff: if archived {
                Some(store.archive_message_cutoff(id)?)
            } else {
                None
            },
            revision,
        },
        BulkChatAction::Mute(mute) => LocalChange::Mute(mute),
    })
}

fn save_change(store: &UiCacheStore, id: &ChatId, change: LocalChange) -> Result<(), AppError> {
    ensure_editable(store, id)?;
    match change {
        LocalChange::Read(read) => store.update_chat_read(id, read),
        LocalChange::Archive {
            archived,
            cutoff,
            revision,
        } => store.update_chat_archive_at(id, archived, cutoff, revision),
        LocalChange::Mute(ChatMute::Off) => store.update_chat_mute(id, false, None),
        LocalChange::Mute(ChatMute::Always) => store.update_chat_mute(id, true, None),
        LocalChange::Mute(ChatMute::Until { epoch_ms }) => {
            store.update_chat_mute(id, true, Some(epoch_ms))
        }
    }
}

fn account_changed() -> AppError {
    AppError::Backend("The account changed or disconnected. Select the chats again.".into())
}

fn scope_changed() -> AppError {
    AppError::Backend("The chat selection changed. Select the chats again.".into())
}

fn summary(action: BulkChatAction, outcomes: &[Result<(), AppError>]) -> Option<AppError> {
    let failed = outcomes.iter().filter(|outcome| outcome.is_err()).count();
    if failed == 0 {
        return None;
    }
    let verb = match action {
        BulkChatAction::Mute(ChatMute::Off) => "Unmute",
        BulkChatAction::Mute(_) => "Mute",
        BulkChatAction::SetArchived(true) => "Archive",
        BulkChatAction::SetArchived(false) => "Unarchive",
        BulkChatAction::SetRead(true) => "Mark as read",
        BulkChatAction::SetRead(false) => "Mark as unread",
    };
    Some(AppError::Protocol(format!(
        "{verb}: {failed} of {} failed. Check the chats and try again.",
        outcomes.len()
    )))
}

#[cfg(test)]
#[path = "bulk_chats_tests.rs"]
mod tests;
