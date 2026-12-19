use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, protocol_failed, send_failed};
use crate::backend::api::{
    CHANNEL_PAGE_SIZE, ChannelPage, ChannelPreview, ChatList, FeatureEvent, StatusDraft,
};
use crate::backend::media_prep::prepare_status_image;
use crate::backend::outbound::{build_media_index, status_recipients};
use crate::backend::store::{ExtractedProtoAction, ProtoMessageMeta, extract_proto_message};
use crate::model::{
    AppError, BackendEvent, ChannelSummary, ChatId, ReceiptStatus, StatusItem, UiMessage,
    avatar_color_index_for,
};
use std::sync::Arc;
use waproto::protobuf::MessageField;
use waproto::whatsapp as wa;
use whatsapp_rust::download::MediaType;
use whatsapp_rust::{
    NewsletterMetadata, NewsletterVerification, StatusPrivacySetting, StatusSendOptions,
    UploadOptions, schemas,
};

const STATUS_FALLBACK_BACKGROUND: u32 = 0xFF1F_2C34;

fn channel_summary(metadata: NewsletterMetadata) -> ChannelSummary {
    let jid = metadata.jid.to_non_ad_string();
    ChannelSummary {
        avatar_color_idx: avatar_color_index_for(&jid),
        id: ChatId::new(jid),
        name: Arc::from(metadata.name),
        description: metadata.description.unwrap_or_default(),
        subscribers: metadata.subscriber_count,
        verified: metadata.verification == NewsletterVerification::Verified,
        unread_count: 0,
        last_post_preview: String::new(),
        last_post_ts: metadata.creation_time.unwrap_or(0) as i64,
    }
}

/// Recheck after preparing the full Favorites list, before sending it, and
/// again after the await before updating the cache. A sent request cannot be retracted.
async fn commit_favorite_if_current(
    current: impl Fn() -> bool,
    send: impl Future<Output = Result<(), AppError>>,
    persist: impl Future<Output = Result<bool, AppError>>,
) -> Result<bool, AppError> {
    if !current() {
        return Ok(false);
    }
    send.await?;
    if !current() {
        return Ok(false);
    }
    persist.await
}

impl BridgeContext {
    pub(super) async fn mark_unread(&self, chat_id: ChatId) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        client
            .chat_actions()
            .mark_chat_as_read(&jid, false, None)
            .await
            .map_err(protocol_failed)?;
        let chat = chat_id.clone();
        self.with_store(move |store| store.update_chat_read(&chat, false))
            .await?;
        self.emit_chat_upserted(&chat_id).await;
        Ok(())
    }

    pub(super) async fn emit_contacts(&self) -> Result<(), AppError> {
        let contacts = self.with_store(|store| store.contacts()).await?;
        self.emit_feature(FeatureEvent::ContactsLoaded(contacts));
        Ok(())
    }

    pub(super) async fn save_contact(
        &self,
        contact: ChatId,
        first_name: String,
        full_name: String,
        sync_to_phone: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let pn = self.contact_phone_jid(&contact).await?;
        let jid = parse_jid(&ChatId::new(pn.as_str()))?;
        self.require_on_whatsapp(&jid).await?;
        client
            .chat_actions()
            .save_contact(
                &jid,
                Some(full_name.clone()),
                Some(first_name.clone()),
                sync_to_phone,
            )
            .await
            .map_err(protocol_failed)?;
        let key = pn.clone();
        self.with_store(move |store| {
            store.upsert_contact(key.as_str(), Some(&full_name), Some(&first_name), None)
        })
        .await?;
        self.emit_contact_chats(&pn).await?;
        self.emit_contacts().await
    }

    pub(super) async fn remove_contact(&self, contact: ChatId) -> Result<(), AppError> {
        let client = self.connected()?;
        let pn = self.contact_phone_jid(&contact).await?;
        client
            .chat_actions()
            .remove_contact(&parse_jid(&ChatId::new(pn.as_str()))?)
            .await
            .map_err(protocol_failed)?;
        let key = pn.clone();
        self.with_store(move |store| store.remove_contact(key.as_str()))
            .await?;
        self.emit_contact_chats(&pn).await?;
        self.emit_contacts().await
    }

    pub(super) async fn emit_lists(&self) -> Result<(), AppError> {
        let client = self.connected()?;
        let view = client.labels().view().await.map_err(protocol_failed)?;
        let lists = view
            .labels
            .iter()
            .filter(|label| label.is_custom() && label.is_active != Some(false))
            .map(|label| ChatList {
                id: Arc::from(label.id.as_str()),
                name: label.name.clone(),
                color: label.color,
                chats: view
                    .memberships
                    .iter()
                    .filter(|member| member.label_id == label.id)
                    .map(|member| ChatId::new(member.chat_jid.to_non_ad_string()))
                    .collect(),
            })
            .collect();
        self.emit_feature(FeatureEvent::ListsLoaded(lists));
        Ok(())
    }

    pub(super) async fn create_list(&self, name: String) -> Result<(), AppError> {
        let client = self.connected()?;
        let view = client.labels().view().await.map_err(protocol_failed)?;
        let next_id = view
            .labels
            .iter()
            .filter_map(|label| label.id.parse::<u64>().ok())
            .max()
            .map_or(1, |highest| highest.saturating_add(1));
        client
            .labels()
            .create_list(&next_id.to_string(), &name, 0)
            .await
            .map_err(protocol_failed)?;
        self.emit_lists().await
    }

    pub(super) async fn rename_list(
        &self,
        list_id: Arc<str>,
        name: String,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        client
            .labels()
            .rename_label(&list_id, &name)
            .await
            .map_err(protocol_failed)?;
        self.emit_lists().await
    }

    pub(super) async fn delete_list(&self, list_id: Arc<str>) -> Result<(), AppError> {
        let client = self.connected()?;
        client
            .labels()
            .delete_label(&list_id)
            .await
            .map_err(protocol_failed)?;
        self.emit_lists().await
    }

    pub(super) async fn set_list_membership(
        &self,
        list_id: Arc<str>,
        chat_id: ChatId,
        member: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        let labels = client.labels();
        let result = if member {
            labels.add_chat_label(&list_id, &jid).await
        } else {
            labels.remove_chat_label(&list_id, &jid).await
        };
        result.map_err(protocol_failed)?;
        self.emit_lists().await
    }

    /// The favourites action carries the whole list, so it is rebuilt from the
    /// cached one rather than sent as a single change.
    pub(super) async fn set_favorite(
        &self,
        chat_id: ChatId,
        favorite: bool,
        scope: Option<crate::backend::api::FavoriteScope>,
    ) -> Result<bool, AppError> {
        let client = self.connected()?;
        let scoped = scope.is_some();
        let same_session = {
            let live = self.account_session.clone();
            let client = client.clone();
            move || {
                scope.as_ref().is_none_or(|s| {
                    live.snapshot(&s.owner).as_ref() == Some(&s.session)
                        && s.session.live().is_some_and(|expected| {
                            client.blocking().session().as_ref() == Some(expected)
                        })
                })
            }
        };
        if !same_session() {
            return Ok(false);
        }
        let target_id = chat_id.clone();
        let current = self
            .with_store(move |store| {
                if scoped
                    && store
                        .favorite_candidates(Some(target_id.as_str()))?
                        .is_empty()
                {
                    return Ok(None);
                }
                store.favorite_jids().map(Some)
            })
            .await?;
        let Some(current) = current else {
            return Ok(false);
        };
        let target = chat_id.as_str().to_string();
        let next: Vec<String> = if current.contains(&target) == favorite {
            current
        } else {
            current
                .into_iter()
                .filter(|jid| *jid != target)
                .chain(favorite.then_some(target.clone()))
                .collect()
        };
        let mut action = wa::sync_action_value::FavoritesAction::default();
        action.favorites = next
            .iter()
            .map(|jid| {
                let mut entry = wa::sync_action_value::favorites_action::Favorite::default();
                entry.id = Some(jid.clone());
                entry
            })
            .collect();
        let mut value = wa::SyncActionValue::default();
        value.favorites_action = MessageField::some(action);
        value.timestamp = Some(wacore::time::now_millis());
        let store_session = same_session.clone();
        let applied = commit_favorite_if_current(
            same_session,
            async {
                client
                    .send_app_state_action(&schemas::FAVORITES, &[], &value)
                    .await
                    .map_err(protocol_failed)?;
                Ok(())
            },
            self.with_store(move |store| {
                // Recheck on the store worker, not only before awaiting its scheduling.
                if !store_session() {
                    return Ok(false);
                }
                store.replace_favorites(&next)?;
                Ok(true)
            }),
        )
        .await?;
        // A picker completion refreshes its own scoped page; don't emit unscoped peer data.
        if applied && !scoped {
            self.emit_chat_upserted(&chat_id).await;
        }
        Ok(applied)
    }

    pub(super) async fn post_status(&self, draft: StatusDraft) -> Result<(), AppError> {
        let client = self.connected()?;
        let saved: Vec<String> = self
            .with_store(|store| store.contacts())
            .await?
            .into_iter()
            .filter(|contact| contact.is_saved)
            .map(|contact| contact.jid.as_str().to_string())
            .collect();
        let audience = client.status().audience();
        let recipients = status_recipients(&saved, audience.as_deref())?;
        use wa::sync_action_value::status_privacy_action::StatusDistributionMode as Mode;
        let privacy = match audience
            .as_ref()
            .and_then(|a| a.mode)
            .and_then(|mode| mode.as_known())
        {
            Some(Mode::ALLOW_LIST) => StatusPrivacySetting::AllowList,
            Some(Mode::DENY_LIST) => StatusPrivacySetting::DenyList,
            _ => StatusPrivacySetting::Contacts,
        };
        let options = StatusSendOptions::default().with_privacy(privacy);

        let (sent, text_preview, background) = match draft {
            StatusDraft::Text {
                text,
                background_argb,
            } => {
                let sent = client
                    .status()
                    .send_text(
                        &text,
                        background_argb,
                        wa::message::extended_text_message::FontType::SYSTEM,
                        &recipients,
                        options,
                    )
                    .await
                    .map_err(send_failed)?;
                (sent, text, background_argb)
            }
            StatusDraft::Image { path, caption } => {
                let (body, thumbnail) = off_thread(move || prepare_status_image(&path)).await?;
                let upload = client
                    .upload(body, MediaType::Image, UploadOptions::default())
                    .await
                    .map_err(|e| AppError::Media(format!("upload failed: {e}")))?;
                let sent = client
                    .status()
                    .send_image(upload, thumbnail, caption.as_deref(), &recipients, options)
                    .await
                    .map_err(send_failed)?;
                let preview = caption.unwrap_or_else(|| "Photo status".to_string());
                (sent, preview, STATUS_FALLBACK_BACKGROUND)
            }
        };
        let own_jid = self.own_jid_string().unwrap_or_else(|| "me".to_string());
        let status = StatusItem {
            id: Arc::from(sent.message_id.as_str()),
            avatar_color_idx: avatar_color_index_for(&own_jid),
            author_jid: Arc::from(own_jid),
            author_name: Arc::from("You"),
            timestamp: wacore::time::now_secs(),
            text_preview,
            bg_color_hex: background,
            seen: true,
            has_media: false,
        };
        let stored = status.clone();
        self.with_store(move |store| store.upsert_status(&stored))
            .await?;
        self.emit_feature(FeatureEvent::StatusPosted(status));
        Ok(())
    }

    /// Returns the followed channels, refreshing the cache and the UI list.
    pub(super) async fn refresh_channels(&self) -> Result<Vec<ChannelSummary>, AppError> {
        let client = self.connected()?;
        let channels: Vec<ChannelSummary> = client
            .newsletter()
            .list_subscribed()
            .await
            .map_err(protocol_failed)?
            .into_iter()
            .map(channel_summary)
            .collect();
        let to_save = channels.clone();
        self.with_store(move |store| store.upsert_channels(&to_save))
            .await?;
        self.emit(BackendEvent::ChannelsLoaded(channels.clone()));
        Ok(channels)
    }

    pub(super) async fn preview_channel(&self, invite_code: String) -> Result<(), AppError> {
        let client = self.connected()?;
        let summary = channel_summary(
            client
                .newsletter()
                .get_metadata_by_invite(&invite_code)
                .await
                .map_err(protocol_failed)?,
        );
        let is_followed = client
            .newsletter()
            .list_subscribed()
            .await
            .map_err(protocol_failed)?
            .iter()
            .any(|followed| followed.jid.to_non_ad_string() == summary.id.as_str());
        self.emit_feature(FeatureEvent::ChannelPreviewed(ChannelPreview {
            summary,
            is_followed,
        }));
        Ok(())
    }

    pub(super) async fn set_channel_followed(
        &self,
        channel_id: ChatId,
        followed: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&channel_id)?;
        if followed {
            client
                .newsletter()
                .join(&jid)
                .await
                .map_err(protocol_failed)?;
        } else {
            client
                .newsletter()
                .leave(&jid)
                .await
                .map_err(protocol_failed)?;
            let key = channel_id.clone();
            self.with_store(move |store| store.remove_channel(key.as_str()))
                .await?;
        }
        self.emit_feature(FeatureEvent::ChannelFollowChanged {
            channel_id,
            followed,
        });
        self.refresh_channels().await.map(drop)
    }

    pub(super) async fn load_channel_messages(
        &self,
        channel_id: ChatId,
        before: Option<u64>,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&channel_id)?;
        let fetched = client
            .newsletter()
            .get_messages(jid, CHANNEL_PAGE_SIZE, before)
            .await
            .map_err(protocol_failed)?;
        let next_before = (fetched.len() as u32 >= CHANNEL_PAGE_SIZE)
            .then(|| fetched.iter().map(|post| post.server_id).min())
            .flatten();
        let sender: Arc<str> = Arc::from(channel_id.as_str());
        let messages: Vec<UiMessage> = {
            let mut posts: Vec<_> = fetched.into_iter().collect();
            posts.sort_by_key(|post| post.server_id);
            posts
                .into_iter()
                .filter_map(|post| {
                    let action = extract_proto_message(
                        ProtoMessageMeta {
                            chat_id: channel_id.clone(),
                            message_id: Arc::from(post.server_id.to_string()),
                            sender_jid: Arc::clone(&sender),
                            sender_name: Arc::from("Channel"),
                            from_me: post.is_sender,
                            timestamp: post.timestamp as i64,
                            receipt: ReceiptStatus::Delivered,
                            is_starred: false,
                        },
                        post.message.as_ref()?,
                    );
                    match action {
                        ExtractedProtoAction::Message(message) => Some(*message),
                        _ => None,
                    }
                })
                .collect()
        };
        self.emit_feature(FeatureEvent::ChannelPageLoaded(ChannelPage {
            channel_id,
            messages,
            next_before,
            is_older: before.is_some(),
        }));
        Ok(())
    }

    pub(super) async fn load_media_index(&self, chat_id: ChatId) -> Result<(), AppError> {
        let index = self
            .with_store(move |store| {
                let candidates = store.query_media_candidates(&chat_id)?;
                Ok(build_media_index(chat_id, &candidates))
            })
            .await?;
        self.emit_feature(FeatureEvent::MediaIndexLoaded(index));
        Ok(())
    }

    pub(super) async fn emit_reactors(
        &self,
        chat_id: ChatId,
        message_id: Arc<str>,
    ) -> Result<(), AppError> {
        let (chat, message) = (chat_id.clone(), Arc::clone(&message_id));
        let reactors = self
            .with_store(move |store| store.reactors(&chat, &message))
            .await?;
        self.emit_feature(FeatureEvent::ReactorsLoaded {
            chat_id,
            message_id,
            reactors,
        });
        Ok(())
    }
}

#[cfg(test)]
mod favorite_tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn favorite_mutation_requires_current_account_at_send_and_cache_commit() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let current = Cell::new(false);
        let sent = Cell::new(0);
        let stored = Cell::new(0);
        let send = || async {
            sent.set(sent.get() + 1);
            Ok(())
        };
        let persist = || async {
            stored.set(stored.get() + 1);
            Ok(true)
        };
        assert!(
            !rt.block_on(commit_favorite_if_current(
                || current.get(),
                send(),
                persist()
            ))
            .unwrap()
        );
        assert_eq!((sent.get(), stored.get()), (0, 0));
        current.set(true);
        assert!(
            !rt.block_on(commit_favorite_if_current(
                || current.get(),
                async {
                    send().await?;
                    current.set(false);
                    Ok(())
                },
                persist()
            ))
            .unwrap()
        );
        assert_eq!((sent.get(), stored.get()), (1, 0));
        current.set(true);
        assert!(
            rt.block_on(commit_favorite_if_current(
                || current.get(),
                async { Err(AppError::Backend("fixture failure".into())) },
                persist()
            ))
            .is_err()
        );
        assert_eq!(stored.get(), 0);
        assert!(
            rt.block_on(commit_favorite_if_current(
                || current.get(),
                send(),
                persist()
            ))
            .unwrap()
        );
        assert_eq!((sent.get(), stored.get()), (2, 1));
    }
}
