use super::BridgeContext;
use super::dispatch::{off_thread, protocol_failed};
use crate::backend::api::{
    BlockedContact, DisappearingTimer, FeatureEvent, PrivacyCategory, PrivacyValue,
};
use crate::backend::media_prep::prepare_profile_photo;
use crate::model::{AppError, ChatId};
use std::path::PathBuf;
use std::sync::Arc;

impl BridgeContext {
    pub(super) async fn emit_privacy(&self) -> Result<(), AppError> {
        let client = self.connected()?;
        let settings = client
            .fetch_privacy_settings()
            .await
            .map_err(protocol_failed)?
            .settings
            .into_iter()
            .map(|setting| (setting.category, setting.value))
            .collect();
        self.emit_feature(FeatureEvent::PrivacyLoaded(settings));
        Ok(())
    }

    pub(super) async fn set_privacy(
        &self,
        category: PrivacyCategory,
        value: PrivacyValue,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        client
            .set_privacy_setting(category, value)
            .await
            .map_err(protocol_failed)?;
        self.emit_privacy().await
    }

    pub(super) async fn emit_blocked(&self) -> Result<(), AppError> {
        let client = self.connected()?;
        let jids: Vec<String> = client
            .blocking()
            .get_blocklist()
            .await
            .map_err(protocol_failed)?
            .into_iter()
            .map(|entry| entry.jid.to_non_ad_string())
            .collect();
        let blocked = self
            .with_store(move |store| {
                jids.into_iter()
                    .map(|jid| {
                        Ok(BlockedContact {
                            name: Arc::from(store.display_name(&jid)?),
                            jid: ChatId::new(jid),
                        })
                    })
                    .collect::<Result<Vec<_>, AppError>>()
            })
            .await?;
        self.emit_feature(FeatureEvent::BlockedLoaded(blocked));
        Ok(())
    }

    pub(super) async fn set_default_timer(&self, timer: DisappearingTimer) -> Result<(), AppError> {
        let client = self.connected()?;
        client
            .set_default_disappearing_mode(timer.secs())
            .await
            .map_err(protocol_failed)?;
        self.emit_feature(FeatureEvent::DefaultTimerChanged(timer));
        Ok(())
    }

    pub(super) async fn set_profile_photo(&self, path: PathBuf) -> Result<(), AppError> {
        let client = self.connected()?;
        let jpeg = off_thread(move || prepare_profile_photo(&path)).await?;
        client
            .profile()
            .set_profile_picture(jpeg.clone())
            .await
            .map_err(protocol_failed)?;
        let dir = self.config.cache_dir.clone();
        let saved = off_thread(move || {
            let target = dir.join(format!("profile_{}.jpg", wacore::time::now_millis()));
            std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&target, jpeg))
                .map_err(|e| AppError::Io(format!("save profile photo: {e}")))?;
            Ok(target)
        })
        .await?;
        self.emit_feature(FeatureEvent::ProfilePhotoChanged(saved));
        Ok(())
    }
}
