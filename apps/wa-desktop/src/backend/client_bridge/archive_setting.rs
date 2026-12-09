use super::BridgeContext;
use crate::backend::api::FeatureEvent;
use wacore::types::events::UnarchiveChatsSettingUpdate;

impl BridgeContext {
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
