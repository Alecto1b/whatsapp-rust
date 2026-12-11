use super::BridgeContext;
use crate::model::{ACTIVE_MESSAGE_WINDOW_LIMIT, BackendEvent, ChatId, ClearScope};
use std::sync::Arc;
use wacore::time::Timestamp;
use wacore::types::events::{ClearChatUpdate, DeleteChatUpdate, DeleteMessageForMeUpdate};
use wacore_binary::{Jid, JidExt};
use waproto::whatsapp::sync_action_value::SyncActionMessageRange;

/// The newest second a remote removal covers: where its range ends, else when it was made.
fn covered_through(range: Option<&SyncActionMessageRange>, made_at: Timestamp) -> i64 {
    range
        .and_then(|range| range.last_message_timestamp)
        .unwrap_or_else(|| made_at.as_secs())
}

impl BridgeContext {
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

    /// Returns whether the store dropped the messages.
    pub(super) async fn clear_cached_chat(&mut self, chat_id: &ChatId, scope: ClearScope) -> bool {
        let cleared = chat_id.clone();
        if let Err(err) = self
            .with_store(move |store| store.clear_chat(&cleared, scope))
            .await
        {
            self.emit_error(err);
            return false;
        }
        self.media_cache.clear_chat_previews(Some(chat_id));
        self.emit(BackendEvent::ChatCleared {
            chat_id: chat_id.clone(),
            scope,
        });
        true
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
        let scope = ClearScope {
            through: covered_through(update.action.message_range.as_option(), update.timestamp),
            keep_starred: !update.delete_starred,
        };
        for chat_id in self.addresses_of(&update.jid).await {
            if self.clear_cached_chat(&chat_id, scope).await {
                self.show_what_a_clear_kept(chat_id).await;
            }
        }
    }

    pub(super) async fn apply_remote_delete_for_me(&self, update: &DeleteMessageForMeUpdate) {
        for chat_id in self.addresses_of(&update.chat_jid).await {
            self.delete_cached_message(chat_id, Arc::from(update.message_id.as_str()))
                .await;
        }
    }

    /// The addresses are one conversation, so it only leaves the list once none
    /// of them holds a message the delete did not cover.
    pub(super) async fn apply_remote_chat_delete(&mut self, update: &DeleteChatUpdate) {
        let scope = ClearScope {
            through: covered_through(update.action.message_range.as_option(), update.timestamp),
            keep_starred: false,
        };
        let addresses = self.addresses_of(&update.jid).await;
        for chat_id in &addresses {
            if !self.clear_cached_chat(chat_id, scope).await {
                return;
            }
        }
        let held = addresses.clone();
        let survives = self
            .with_store(move |store| {
                held.iter().try_fold(false, |found, chat_id| {
                    Ok(found || !store.query_messages(chat_id, None, 1)?.0.is_empty())
                })
            })
            .await;
        match survives {
            Ok(true) => {
                for chat_id in addresses {
                    self.show_what_a_clear_kept(chat_id).await;
                }
            }
            Ok(false) => {
                for chat_id in addresses {
                    let emptied = chat_id.clone();
                    match self
                        .with_store(move |store| store.delete_chat(&emptied))
                        .await
                    {
                        Ok(()) => self.emit(BackendEvent::ChatRemoved(chat_id)),
                        Err(err) => self.emit_error(err),
                    }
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
