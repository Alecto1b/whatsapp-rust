use super::BridgeContext;
use crate::backend::api::{FeatureCommand, FeatureEvent};
use crate::backend::store::UiCacheStore;
use crate::model::{AppError, BackendEvent, ChatId};
use std::fmt::Display;
use std::sync::Arc;
use wacore_binary::Jid;
use whatsapp_rust::{Client, SendOptions};

impl BridgeContext {
    pub(super) async fn handle_feature(&self, command: FeatureCommand) {
        if let Err(err) = self.run_feature(command).await {
            self.emit_error(err);
        }
    }

    async fn run_feature(&self, command: FeatureCommand) -> Result<(), AppError> {
        match command {
            FeatureCommand::Forward { sources, targets } => self.forward(sources, targets).await,
            FeatureCommand::SendContacts { chat_id, contacts } => {
                self.send_contacts(chat_id, contacts).await
            }
            FeatureCommand::SendPoll { chat_id, poll } => self.send_poll(chat_id, poll).await,
            FeatureCommand::VotePoll {
                chat_id,
                message_id,
                option_index,
            } => self.vote_poll(chat_id, message_id, option_index).await,
            FeatureCommand::SendEvent { chat_id, event } => self.send_event(chat_id, event).await,
            FeatureCommand::SendVoiceNote { chat_id, clip } => {
                self.send_voice_note(chat_id, clip).await
            }
            FeatureCommand::SetRecording { chat_id, recording } => {
                self.set_recording(chat_id, recording).await
            }
            FeatureCommand::SendStickerFile { chat_id, path } => {
                self.send_sticker_file(chat_id, path).await
            }
            FeatureCommand::SendSticker { chat_id, sticker } => {
                self.send_library_sticker(chat_id, *sticker).await
            }
            FeatureCommand::LoadStickers => self.load_stickers().await,
            FeatureCommand::MarkUnread { chat_id } => self.mark_unread(chat_id).await,
            FeatureCommand::LoadContacts => self.emit_contacts().await,
            FeatureCommand::SaveContact {
                jid,
                first_name,
                full_name,
                sync_to_phone,
            } => {
                self.save_contact(jid, first_name, full_name, sync_to_phone)
                    .await
            }
            FeatureCommand::RemoveContact { jid } => self.remove_contact(jid).await,
            FeatureCommand::LookUpNumber { digits } => {
                self.look_up_number(digits).await;
                Ok(())
            }
            FeatureCommand::LoadLists => self.emit_lists().await,
            FeatureCommand::CreateList { name } => self.create_list(name).await,
            FeatureCommand::RenameList { list_id, name } => self.rename_list(list_id, name).await,
            FeatureCommand::DeleteList { list_id } => self.delete_list(list_id).await,
            FeatureCommand::SetListMembership {
                list_id,
                chat_id,
                member,
            } => self.set_list_membership(list_id, chat_id, member).await,
            FeatureCommand::LoadChatsById { chat_ids } => {
                for chat_id in &chat_ids {
                    self.emit_chat_upserted(chat_id).await;
                }
                Ok(())
            }
            FeatureCommand::LoadReactors {
                chat_id,
                message_id,
            } => self.emit_reactors(chat_id, message_id).await,
            FeatureCommand::SetFavorite { chat_id, favorite } => {
                self.set_favorite(chat_id, favorite).await
            }
            FeatureCommand::PostStatus(draft) => self.post_status(draft).await,
            FeatureCommand::PreviewChannel { invite_code } => {
                self.preview_channel(invite_code).await
            }
            FeatureCommand::FollowChannel { channel_id } => {
                self.set_channel_followed(channel_id, true).await
            }
            FeatureCommand::UnfollowChannel { channel_id } => {
                self.set_channel_followed(channel_id, false).await
            }
            FeatureCommand::LoadChannelMessages { channel_id, before } => {
                self.load_channel_messages(channel_id, before).await
            }
            FeatureCommand::LoadMediaIndex { chat_id } => self.load_media_index(chat_id).await,
            FeatureCommand::LoadMediaHub { ticket, query } => {
                self.load_media_hub(ticket, query);
                Ok(())
            }
            FeatureCommand::CheckVoicePair(pair) => {
                let allowed = if self.own_jid_string().as_deref() == Some(pair.owner.as_ref()) {
                    let candidate = pair.clone();
                    let files = self.config.data_dir.join("media").join("files");
                    self.with_store(move |store| store.can_chain_voice_pair(&candidate, &files))
                        .await
                        .unwrap_or(false)
                } else {
                    false
                };
                self.emit_feature(FeatureEvent::VoicePairChecked { pair, allowed });
                Ok(())
            }
            FeatureCommand::LoadPrivacy => self.emit_privacy().await,
            FeatureCommand::SetPrivacy { category, value } => {
                self.set_privacy(category, value).await
            }
            FeatureCommand::LoadBlocked => self.emit_blocked().await,
            FeatureCommand::SetDefaultTimer(timer) => self.set_default_timer(timer).await,
            FeatureCommand::SetChatTimer { chat_id, timer } => {
                let failed = chat_id.clone();
                let result = self.set_chat_timer(chat_id, timer).await;
                if result.is_err() {
                    self.emit_feature(FeatureEvent::ChatTimerFailed { chat_id: failed });
                }
                result
            }
            FeatureCommand::LoadSecurityCode { chat_id } => {
                self.load_security_code(chat_id).await;
                Ok(())
            }
            FeatureCommand::SetProfilePhoto { path } => self.set_profile_photo(path).await,
            FeatureCommand::Group(command) => self.run_group(command).await,
        }
    }

    pub(super) fn connected(&self) -> Result<Arc<Client>, AppError> {
        self.client
            .clone()
            .ok_or_else(|| AppError::Backend("Not connected".to_string()))
    }

    pub(super) fn emit_feature(&self, event: FeatureEvent) {
        self.emit(BackendEvent::Feature(Box::new(event)));
    }

    pub(super) async fn with_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&UiCacheStore) -> Result<T, AppError> + Send + 'static,
    ) -> Result<T, AppError> {
        let store = self.store.clone();
        off_thread(move || work(&store)).await
    }
}

pub(super) async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| AppError::Backend(format!("background task: {e}")))?
}

/// A message sent into a chat with a timer must carry it, or it never
/// disappears on the other devices.
pub(super) async fn send_options(store: &UiCacheStore, chat_id: &ChatId) -> SendOptions {
    let (store, chat_id) = (store.clone(), chat_id.clone());
    match off_thread(move || store.chat_timer(&chat_id)).await {
        Ok(Some(secs)) => SendOptions::default().with_ephemeral_expiration(secs),
        Ok(None) => SendOptions::default(),
        Err(err) => {
            log::warn!("read chat timer: {err}");
            SendOptions::default()
        }
    }
}

pub(super) fn parse_jid(chat_id: &ChatId) -> Result<Jid, AppError> {
    chat_id
        .as_str()
        .parse()
        .map_err(|_| AppError::Backend("Invalid chat address".to_string()))
}

pub(super) fn send_failed(error: impl Display) -> AppError {
    AppError::Send(error.to_string())
}

pub(super) fn protocol_failed(error: impl Display) -> AppError {
    AppError::Protocol(error.to_string())
}
