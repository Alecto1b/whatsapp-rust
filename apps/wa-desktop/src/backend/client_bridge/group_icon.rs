use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid};
use crate::backend::api::{GroupEvent, IconError};
use crate::backend::media_prep::prepare_profile_photo;
use crate::model::{BackendEvent, ChatId};
use std::fmt::Display;
use std::path::{Path, PathBuf};

/// WhatsApp Web refuses a photo with a side below this.
const MIN_SIDE: u32 = 192;

fn failed(error: impl Display) -> IconError {
    log::warn!("group icon not changed: {error}");
    IconError::Failed
}

fn prepare_icon(path: &Path) -> Result<Vec<u8>, IconError> {
    let (width, height) = image::image_dimensions(path).map_err(failed)?;
    if width.min(height) < MIN_SIDE {
        return Err(IconError::TooSmall);
    }
    prepare_profile_photo(path).map_err(failed)
}

impl BridgeContext {
    pub(super) async fn set_group_icon(&self, chat_id: ChatId, path: Option<PathBuf>) {
        let removed = path.is_none();
        let result = match path {
            Some(path) => self.upload_group_icon(&chat_id, path).await,
            None => self.remove_group_icon(&chat_id).await,
        };
        self.emit_group(GroupEvent::IconAnswered {
            chat_id,
            removed,
            result,
        });
    }

    async fn upload_group_icon(&self, chat_id: &ChatId, path: PathBuf) -> Result<(), IconError> {
        let jpeg = off_thread(move || Ok(prepare_icon(&path)))
            .await
            .map_err(failed)??;
        let client = self.connected().map_err(failed)?;
        let group = parse_jid(chat_id).map_err(failed)?;
        let response = client
            .groups()
            .set_profile_picture(group, jpeg.clone())
            .await
            .map_err(failed)?;
        self.keep_group_icon(chat_id, &response.id, jpeg).await;
        Ok(())
    }

    async fn remove_group_icon(&self, chat_id: &ChatId) -> Result<(), IconError> {
        let client = self.connected().map_err(failed)?;
        let group = parse_jid(chat_id).map_err(failed)?;
        client
            .groups()
            .remove_profile_picture(group)
            .await
            .map_err(failed)?;
        let (key, media) = (chat_id.clone(), self.media_cache.clone());
        if let Err(err) = self
            .with_store(move |store| {
                media.forget_avatar(&key);
                store.update_chat_avatar(&key, None, None)
            })
            .await
        {
            log::warn!("removed group icon still cached: {err}");
        }
        self.emit_chat_upserted(chat_id).await;
        Ok(())
    }

    /// The server already has the new icon, so a failure here only delays showing it.
    async fn keep_group_icon(&self, chat_id: &ChatId, picture_id: &str, jpeg: Vec<u8>) {
        let ticket = self.media_cache.avatar_ticket(chat_id);
        let store = self.store.clone();
        let (key, id) = (chat_id.clone(), picture_id.to_string());
        let stored = self
            .media_cache
            .store_avatar_bytes(ticket, picture_id, jpeg, move |path| {
                store.update_chat_avatar(&key, Some(path), Some(&id))
            })
            .await;
        let path = match stored {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(err) => {
                log::warn!("new group icon not cached: {err}");
                return;
            }
        };
        self.emit(BackendEvent::AvatarReady {
            chat_id: chat_id.clone(),
            path,
        });
        self.emit_chat_upserted(chat_id).await;
    }
}
