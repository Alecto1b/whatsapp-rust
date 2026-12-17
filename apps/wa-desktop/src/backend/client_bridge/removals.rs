use super::BridgeContext;
use crate::model::{ACTIVE_MESSAGE_WINDOW_LIMIT, AppError, BackendEvent, ChatId, ClearScope};
use std::sync::Arc;
use wacore::types::events::{ClearChatUpdate, DeleteChatUpdate, DeleteMessageForMeUpdate};
use wacore_binary::{Jid, JidExt};
use waproto::whatsapp::sync_action_value::SyncActionMessageRange;

#[path = "removal_bound.rs"]
mod removal_bound;

impl BridgeContext {
    /// Do not promote ambiguous remote coverage into a chat-wide cutoff. An
    /// action timestamp identifies the mutation, not the last covered message.
    fn remote_scope(
        &self,
        range: Option<&SyncActionMessageRange>,
        keep_starred: bool,
        from_full_sync: bool,
    ) -> Option<ClearScope> {
        let through = range.and_then(removal_bound::scalar_bound);
        if through.is_none() {
            const NOTICE: &str = "Couldn't verify which messages the other device removed. Local messages were kept.";
            self.note_incomplete_remote_removal(NOTICE, from_full_sync);
        }
        through.map(|through| ClearScope {
            through,
            keep_starred,
        })
    }

    fn note_incomplete_remote_removal(&self, notice: &str, from_full_sync: bool) {
        if from_full_sync {
            log::debug!("{notice}");
        } else {
            self.emit_error(AppError::Protocol(notice.into()));
        }
    }

    /// Another device can name a chat by its phone number or its hidden
    /// identifier, whichever the cache did not file it under.
    async fn addresses_of(&self, jid: &Jid) -> Vec<ChatId> {
        let named = ChatId::new(jid.to_non_ad_string());
        if jid.is_group() {
            return vec![named];
        }
        let Ok(pn) = self.contact_phone_jid(&named).await else {
            return vec![named];
        };
        let others = self
            .with_store(move |store| store.chats_of_contact(&pn))
            .await
            .unwrap_or_else(|err| {
                self.emit_error(err);
                Vec::new()
            });
        let others = others
            .into_iter()
            .map(ChatId::new)
            .filter(|chat| *chat != named);
        std::iter::once(named.clone()).chain(others).collect()
    }

    /// On success, report whether a covered starred message was kept.
    pub(super) async fn clear_cached_chat(
        &mut self,
        chat_id: &ChatId,
        scope: ClearScope,
    ) -> Option<bool> {
        let cleared = chat_id.clone();
        let kept_starred = match self
            .with_store(move |store| store.clear_chat(&cleared, scope))
            .await
        {
            Ok(kept_starred) => kept_starred,
            Err(err) => {
                self.emit_error(err);
                return None;
            }
        };
        self.media_cache.clear_chat_previews(Some(chat_id));
        self.emit(BackendEvent::ChatCleared {
            chat_id: chat_id.clone(),
            scope,
        });
        Some(kept_starred)
    }

    async fn show_what_a_clear_kept(&self, chat_id: ChatId) {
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

    pub(super) async fn apply_remote_clear(&mut self, update: &ClearChatUpdate) {
        // WA Web's clear keeps messages starred after the action, even when
        // delete_starred is set. The cache records the current star, not when
        // it changed. Apply only the nonstarred part we can represent.
        let Some(scope) = self.remote_scope(
            update.action.message_range.as_option(),
            true,
            update.from_full_sync,
        ) else {
            return;
        };
        let mut kept_starred = false;
        for chat_id in self.addresses_of(&update.jid).await {
            if let Some(kept) = self.clear_cached_chat(&chat_id, scope).await {
                kept_starred |= kept;
                self.show_what_a_clear_kept(chat_id).await;
            }
        }
        if kept_starred && update.delete_starred {
            self.note_incomplete_remote_removal(
                "Some starred messages were kept because their star times couldn't be verified.",
                update.from_full_sync,
            );
        }
    }

    pub(super) async fn apply_remote_delete_for_me(&self, update: &DeleteMessageForMeUpdate) {
        let chat = update.chat_jid.clone();
        let participant = update.participant_jid.clone();
        let from_me = update.from_me;
        let message_id: Arc<str> = Arc::from(update.message_id.as_str());
        let lookup_id = Arc::clone(&message_id);
        let removed = self
            .with_store(move |store| {
                store.delete_linked_message(&chat, &lookup_id, from_me, participant.as_ref())
            })
            .await;
        match removed {
            Ok(removed) => {
                for chat_id in removed {
                    self.emit(BackendEvent::MessageRemoved {
                        chat_id: chat_id.clone(),
                        message_id: Arc::clone(&message_id),
                    });
                    self.emit_chat_upserted(&chat_id).await;
                }
            }
            Err(err) => self.emit_error(err),
        }
    }

    /// The addresses are one conversation, so it only leaves the list once none
    /// of them holds a message the delete did not cover.
    pub(super) async fn apply_remote_chat_delete(&mut self, update: &DeleteChatUpdate) {
        let Some(scope) = self.remote_scope(
            update.action.message_range.as_option(),
            false,
            update.from_full_sync,
        ) else {
            return;
        };
        let addresses = self.addresses_of(&update.jid).await;
        for chat_id in &addresses {
            if self.clear_cached_chat(chat_id, scope).await.is_none() {
                return;
            }
        }
        let held = addresses.clone();
        match self
            .with_store(move |store| store.retire_empty_chat_aliases(&held))
            .await
        {
            Ok(false) => {
                for chat_id in addresses {
                    self.show_what_a_clear_kept(chat_id).await;
                }
            }
            Ok(true) => {
                for chat_id in addresses {
                    self.emit(BackendEvent::ChatRemoved(chat_id));
                }
            }
            Err(err) => self.emit_error(err),
        }
        self.emit_current_chats_page().await;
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
