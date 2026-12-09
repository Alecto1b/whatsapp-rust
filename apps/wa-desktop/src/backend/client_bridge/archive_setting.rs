use super::BridgeContext;
use crate::backend::api::FeatureEvent;
use crate::model::ChatId;
use wacore::types::events::{ArchiveUpdate, UnarchiveChatsSettingUpdate};

impl BridgeContext {
    pub(super) async fn apply_archive_update(&self, update: &ArchiveUpdate) {
        let chat_id = ChatId::new(update.jid.to_non_ad_string());
        let archived = update.action.archived.unwrap_or(false);
        let range_end = update
            .action
            .message_range
            .as_option()
            .and_then(|range| range.last_message_timestamp);
        let cid = chat_id.clone();
        match self
            .with_store(move |store| store.update_chat_archive(&cid, archived, range_end))
            .await
        {
            Ok(()) => {
                self.emit_chat_upserted(&chat_id).await;
                self.emit_current_chats_page().await;
            }
            Err(err) => log::warn!("could not apply the archive update: {err}"),
        }
    }

    pub(super) async fn emit_archive_setting(&self) {
        match self.with_store(|store| store.unarchive_chats()).await {
            Ok(unarchive_chats) => {
                self.emit_feature(FeatureEvent::ArchiveSettingLoaded { unarchive_chats });
            }
            Err(err) => log::warn!("could not read the archive setting: {err}"),
        }
    }

    pub(super) async fn apply_unarchive_setting(&self, update: &UnarchiveChatsSettingUpdate) {
        let unarchive_chats = update.unarchive_chats;
        match self
            .with_store(move |store| store.set_unarchive_chats(unarchive_chats))
            .await
        {
            Ok(()) => self.emit_feature(FeatureEvent::ArchiveSettingLoaded {
                unarchive_chats: Some(unarchive_chats),
            }),
            Err(err) => self.emit_error(err),
        }
    }
}
