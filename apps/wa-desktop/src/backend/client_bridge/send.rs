use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, protocol_failed, send_failed, send_options};
use crate::backend::api::{
    ContactCard, EventRequest, FeatureEvent, PollRequest, StickerItem, VoiceClip,
};
use crate::backend::media_prep::{STICKER_DIM, prepare_sticker};
use crate::backend::outbound::{
    OWN_VOTER, contacts_label, contacts_message, event_label, library_sticker_proto,
    new_poll_content, rebuild_message, sticker_proto, tally_votes, toggle_selection, validate_poll,
};
use crate::backend::store::sticker_id;
use crate::model::{
    AppError, BackendEvent, ChatId, MediaAttachment, MediaDownloadState, MediaKind, MessageContent,
    ReceiptStatus, UiMessage, avatar_color_index_for,
};
use base64::Engine as _;
use std::path::PathBuf;
use std::sync::Arc;
use wacore::proto_helpers::MessageExt;
use wacore_binary::{Jid, JidExt};
use waproto::whatsapp as wa;
use whatsapp_rust::download::MediaType;
use whatsapp_rust::media::{AudioOptions, audio_message};
use whatsapp_rust::upload::UploadResponse;
use whatsapp_rust::{
    EventCreationParams, MessageId, MessageRef, MessageSecret, PollRef, SendRequest, UploadOptions,
};

const VOICE_MIME: &str = "audio/ogg; codecs=opus";
const STICKER_MIME: &str = "image/webp";
const STICKER_PREVIEW_BATCH: usize = 12;

fn reject_read_only_event_sources(sources: &[UiMessage]) -> Result<(), AppError> {
    if sources
        .iter()
        .any(|source| matches!(&source.content, MessageContent::ReceivedEvent(_)))
    {
        return Err(AppError::Send(
            "This message can't be forwarded".to_string(),
        ));
    }
    Ok(())
}

pub(super) struct Outbound {
    pub chat_id: ChatId,
    pub message_id: Arc<str>,
    pub content: MessageContent,
    pub is_forwarded: bool,
    pub sender: Option<Jid>,
}

pub(super) fn uploaded_attachment(
    kind: MediaKind,
    mime_type: &str,
    upload: &UploadResponse,
    local_path: PathBuf,
) -> MediaAttachment {
    MediaAttachment {
        kind,
        mime_type: mime_type.to_string(),
        file_name: local_path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        file_size_bytes: Some(upload.file_length),
        duration_secs: None,
        width: None,
        height: None,
        waveform: Vec::new(),
        local_path: Some(local_path),
        thumb_path: None,
        thumbnail: None,
        download_state: MediaDownloadState::Ready,
        direct_path: Some(upload.direct_path.clone()),
        media_key: Some(upload.media_key.to_vec()),
        file_sha256: Some(upload.file_sha256.to_vec()),
        file_enc_sha256: Some(upload.file_enc_sha256.to_vec()),
    }
}

/// The secret travels on the outer envelope, or inside it for wrapped messages.
pub(super) fn poll_secret(payload: &wa::Message) -> Option<MessageSecret> {
    let of = |message: &wa::Message| {
        message
            .message_context_info
            .as_option()
            .and_then(|info| info.message_secret.clone())
    };
    let bytes = of(payload).or_else(|| of(payload.get_base_message()))?;
    MessageSecret::try_from(bytes).ok()
}

fn allows_many_choices(payload: &wa::Message) -> bool {
    let base = payload.get_base_message();
    base.poll_creation_message
        .as_option()
        .or_else(|| base.poll_creation_message_v2.as_option())
        .or_else(|| base.poll_creation_message_v3.as_option())
        .is_some_and(|poll| poll.selectable_options_count != Some(1))
}

fn forwarded_content(source: &MessageContent) -> MessageContent {
    let mut content = source.clone();
    // Completion is keyed to the source message, not the newly sent copy.
    if let MessageContent::Media { attachment, .. } = &mut content
        && attachment.download_state == MediaDownloadState::Downloading
    {
        attachment.download_state = MediaDownloadState::RemoteAvailable;
    }
    content
}

impl BridgeContext {
    pub(super) async fn publish_outbound(
        &self,
        outbound: Outbound,
        payload: &wa::Message,
    ) -> Result<(), AppError> {
        let connected_owner = self.own_jid_string();
        let own_jid: Arc<str> = Arc::from(
            outbound
                .sender
                .map(|jid| jid.to_non_ad_string())
                .or_else(|| connected_owner.clone())
                .unwrap_or_else(|| "me".to_string()),
        );
        let message = UiMessage {
            id: outbound.message_id,
            chat_id: outbound.chat_id,
            sender_color_idx: avatar_color_index_for(&own_jid),
            sender_jid: own_jid,
            sender_name: Arc::from("You"),
            from_me: true,
            timestamp: wacore::time::now_secs(),
            content: outbound.content,
            receipt: ReceiptStatus::Sent,
            is_edited: false,
            is_starred: false,
            is_forwarded: outbound.is_forwarded,
            quoted: None,
            reactions: Vec::new(),
        };
        let stored = message.clone();
        let body = payload.clone();
        let summary = self
            .with_store(move |store| {
                let summary = store.upsert_sent_message(&stored)?;
                store.save_payload(&stored.chat_id, &stored.id, &body)?;
                Ok(summary)
            })
            .await?;
        if let Some(owner) = connected_owner {
            self.emit(BackendEvent::OutgoingMessageSent {
                owner: Arc::from(owner),
            });
        }
        self.emit(BackendEvent::MessageUpserted(Box::new(message)));
        self.emit(BackendEvent::ChatUpserted(Box::new(summary)));
        Ok(())
    }

    async fn send_and_publish(
        &self,
        chat_id: ChatId,
        body: wa::Message,
        content: MessageContent,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        let options = send_options(&self.store, &chat_id).await;
        let sent = client
            .send(SendRequest::new(&jid, body).with_options(options))
            .await
            .map_err(send_failed)?;
        self.publish_outbound(
            Outbound {
                chat_id,
                message_id: Arc::from(sent.message_id.as_str()),
                content,
                is_forwarded: false,
                sender: None,
            },
            &sent.message,
        )
        .await
    }

    pub(super) async fn forward(
        &self,
        sources: Vec<UiMessage>,
        targets: Vec<ChatId>,
    ) -> Result<(), AppError> {
        reject_read_only_event_sources(&sources)?;
        let client = self.connected()?;
        for target in &targets {
            let jid = parse_jid(target)?;
            for source in &sources {
                let chat_id = source.chat_id.clone();
                let message_id = Arc::clone(&source.id);
                let original = self
                    .with_store(move |store| store.load_payload(&chat_id, &message_id))
                    .await?
                    .or_else(|| rebuild_message(&source.content))
                    .ok_or_else(|| AppError::Send("This message can't be forwarded".to_string()))?;
                let options = send_options(&self.store, target).await;
                let sent = client
                    .send(
                        SendRequest::new(&jid, original.get_base_message().prepare_for_forward())
                            .with_options(options),
                    )
                    .await
                    .map_err(send_failed)?;
                self.publish_outbound(
                    Outbound {
                        chat_id: target.clone(),
                        message_id: Arc::from(sent.message_id.as_str()),
                        content: forwarded_content(&source.content),
                        is_forwarded: true,
                        sender: None,
                    },
                    &sent.message,
                )
                .await?;
            }
        }
        Ok(())
    }

    pub(super) async fn send_contacts(
        &self,
        chat_id: ChatId,
        contacts: Vec<ContactCard>,
    ) -> Result<(), AppError> {
        let body = contacts_message(&contacts)
            .ok_or_else(|| AppError::Send("No contacts selected".to_string()))?;
        let names: Vec<&str> = contacts.iter().map(|card| card.name.as_str()).collect();
        let content = MessageContent::Unsupported(contacts_label(&names));
        self.send_and_publish(chat_id, body, content).await
    }

    pub(super) async fn send_poll(
        &self,
        chat_id: ChatId,
        request: PollRequest,
    ) -> Result<(), AppError> {
        let poll = validate_poll(&request)?;
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        let selectable = if poll.allow_multiple {
            poll.options.len() as u32
        } else {
            1
        };
        let options = send_options(&self.store, &chat_id).await;
        let created = client
            .polls()
            .create_with_options(jid, &poll.question, &poll.options, selectable, options)
            .await
            .map_err(send_failed)?;
        let sent = created.send_result();
        self.publish_outbound(
            Outbound {
                chat_id,
                message_id: Arc::from(sent.message_id.as_str()),
                content: new_poll_content(&poll),
                is_forwarded: false,
                sender: Some(created.creator().clone()),
            },
            &sent.message,
        )
        .await
    }

    pub(super) async fn vote_poll(
        &self,
        chat_id: ChatId,
        message_id: Arc<str>,
        option_index: usize,
    ) -> Result<(), AppError> {
        let unavailable =
            || AppError::Send("This poll can't be voted on from this device".to_string());
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        let (chat, id) = (chat_id.clone(), Arc::clone(&message_id));
        let (message, payload) = self
            .with_store(move |store| {
                Ok((
                    store.get_message(&chat, &id)?,
                    store.load_payload(&chat, &id)?,
                ))
            })
            .await?;
        let message = message.ok_or_else(unavailable)?;
        let payload = payload.ok_or_else(unavailable)?;
        let MessageContent::Poll {
            question, options, ..
        } = &message.content
        else {
            return Err(unavailable());
        };
        let secret = poll_secret(&payload).ok_or_else(unavailable)?;
        let creator = message
            .sender_jid
            .parse::<Jid>()
            .ok()
            .or_else(|| client.pn())
            .ok_or_else(unavailable)?;

        let selected: Vec<usize> = options
            .iter()
            .enumerate()
            .filter(|(_, option)| option.selected_by_me)
            .map(|(index, _)| index)
            .collect();
        let names: Vec<String> = options.iter().map(|option| option.name.clone()).collect();
        let chosen: Vec<String> =
            toggle_selection(&selected, option_index, allows_many_choices(&payload))
                .into_iter()
                .filter_map(|index| names.get(index).cloned())
                .collect();

        let target_id = MessageId::new(message_id.as_ref()).map_err(send_failed)?;
        let sender = (!message.from_me && jid.is_group()).then_some(&creator);
        let reference =
            MessageRef::new(&jid, target_id, sender, message.from_me).map_err(send_failed)?;
        let target = PollRef::new(reference, &creator, &secret).map_err(send_failed)?;
        client
            .polls()
            .vote(&target, &chosen)
            .await
            .map_err(send_failed)?;

        let hashes: Vec<Vec<u8>> = chosen
            .iter()
            .map(|name| wacore::poll::compute_option_hash(name).to_vec())
            .collect();
        let content = self
            .store_vote(
                chat_id.clone(),
                Arc::clone(&message_id),
                (question.clone(), names),
                (OWN_VOTER.to_string(), hashes, wacore::time::now_millis()),
            )
            .await?;
        self.emit_feature(FeatureEvent::MessageContentChanged {
            chat_id,
            message_id,
            content,
        });
        Ok(())
    }

    pub(super) async fn store_vote(
        &self,
        chat_id: ChatId,
        poll_id: Arc<str>,
        (question, names): (String, Vec<String>),
        (voter, hashes, timestamp_ms): (String, Vec<Vec<u8>>, i64),
    ) -> Result<MessageContent, AppError> {
        self.with_store(move |store| {
            store.record_poll_vote(&chat_id, &poll_id, &voter, &hashes, timestamp_ms)?;
            let votes = store.poll_votes(&chat_id, &poll_id)?;
            let content = tally_votes(&question, &names, &votes);
            store.set_message_content(&chat_id, &poll_id, &content)?;
            Ok(content)
        })
        .await
    }

    pub(super) async fn send_event(
        &self,
        chat_id: ChatId,
        event: EventRequest,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        let location = event.location.map(|name| {
            let mut location = wa::message::LocationMessage::default();
            location.name = Some(name);
            location
        });
        let params = EventCreationParams::builder()
            .name(event.name.clone())
            .maybe_description(event.description)
            .start_time(event.start_ts)
            .maybe_end_time(event.end_ts)
            .maybe_location(location)
            .build();
        let options = send_options(&self.store, &chat_id).await;
        let created = client
            .events()
            .create_with_options(jid, params, options)
            .await
            .map_err(send_failed)?;
        let sent = created.send_result();
        self.publish_outbound(
            Outbound {
                chat_id,
                message_id: Arc::from(sent.message_id.as_str()),
                content: MessageContent::Unsupported(event_label(&event.name)),
                is_forwarded: false,
                sender: Some(created.creator().clone()),
            },
            &sent.message,
        )
        .await
    }

    pub(super) async fn send_voice_note(
        &self,
        chat_id: ChatId,
        clip: VoiceClip,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let path = clip.path.clone();
        let bytes = off_thread(move || {
            std::fs::read(&path).map_err(|e| AppError::Io(format!("read voice note: {e}")))
        })
        .await?;
        let upload = client
            .upload(bytes, MediaType::Ptt, UploadOptions::default())
            .await
            .map_err(|e| AppError::Media(format!("upload failed: {e}")))?;
        let attachment = MediaAttachment {
            duration_secs: Some(clip.duration_secs),
            waveform: clip.waveform.clone(),
            ..uploaded_attachment(MediaKind::VoiceNote, VOICE_MIME, &upload, clip.path)
        };
        let body = audio_message(
            upload,
            AudioOptions::default()
                .with_ptt(true)
                .with_duration_seconds(clip.duration_secs)
                .with_waveform(clip.waveform),
        );
        let content = MessageContent::Media {
            attachment: Box::new(attachment),
            caption: None,
        };
        self.send_and_publish(chat_id, body, content).await
    }

    pub(super) async fn set_recording(
        &self,
        chat_id: ChatId,
        recording: bool,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let jid = parse_jid(&chat_id)?;
        let result = if recording {
            client.chatstate().send_recording(&jid).await
        } else {
            client.chatstate().send_paused(&jid).await
        };
        result.map_err(protocol_failed)
    }

    pub(super) async fn send_sticker_file(
        &self,
        chat_id: ChatId,
        path: PathBuf,
    ) -> Result<(), AppError> {
        let client = self.connected()?;
        let prepared = off_thread(move || prepare_sticker(&path)).await?;
        let upload = client
            .upload(
                prepared.webp.clone(),
                MediaType::Sticker,
                UploadOptions::default(),
            )
            .await
            .map_err(|e| AppError::Media(format!("upload failed: {e}")))?;
        let stem = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(upload.file_sha256);
        let dir = self.config.cache_dir.join("stickers");
        let local_path = dir.join(format!("{stem}.webp"));
        let (target, webp) = (local_path.clone(), prepared.webp);
        off_thread(move || {
            std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&target, webp))
                .map_err(|e| AppError::Io(format!("save sticker: {e}")))
        })
        .await?;
        let attachment = MediaAttachment {
            width: Some(STICKER_DIM),
            height: Some(STICKER_DIM),
            ..uploaded_attachment(MediaKind::Sticker, STICKER_MIME, &upload, local_path)
        };
        let body = sticker_proto(&attachment, prepared.is_animated)
            .ok_or_else(|| AppError::Media("Sticker upload was incomplete".to_string()))?;
        let item = StickerItem {
            id: sticker_id(&upload.file_sha256),
            attachment,
            is_animated: prepared.is_animated,
            is_favorite: false,
            last_used_ts: 0,
        };
        self.deliver_sticker(chat_id, item, body).await
    }

    pub(super) async fn send_library_sticker(
        &self,
        chat_id: ChatId,
        sticker: StickerItem,
    ) -> Result<(), AppError> {
        let body = library_sticker_proto(&sticker)?;
        self.deliver_sticker(chat_id, sticker, body).await
    }

    async fn deliver_sticker(
        &self,
        chat_id: ChatId,
        sticker: StickerItem,
        body: wa::Message,
    ) -> Result<(), AppError> {
        let content = MessageContent::Media {
            attachment: Box::new(sticker.attachment.clone()),
            caption: None,
        };
        self.send_and_publish(chat_id, body, content).await?;
        let used = StickerItem {
            last_used_ts: wacore::time::now_secs(),
            ..sticker
        };
        self.with_store(move |store| store.remember_sticker(&used))
            .await?;
        self.emit_stickers().await.map(drop)
    }

    pub(super) async fn emit_stickers(&self) -> Result<Vec<StickerItem>, AppError> {
        let stickers = self.with_store(|store| store.list_stickers()).await?;
        self.emit_feature(FeatureEvent::StickersLoaded(stickers.clone()));
        Ok(stickers)
    }

    pub(super) async fn load_stickers(&self) -> Result<(), AppError> {
        let stickers = self.emit_stickers().await?;
        let Ok(client) = self.connected() else {
            return Ok(());
        };
        let missing: Vec<StickerItem> = stickers
            .into_iter()
            .filter(|item| item.attachment.local_path.is_none())
            .take(STICKER_PREVIEW_BATCH)
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let chat = ChatId::from("stickers");
        for item in missing {
            let Ok(file) = self
                .media_cache
                .download_attachment(&client, &chat, &item.id, &item.attachment)
                .await
            else {
                continue;
            };
            let downloaded = StickerItem {
                attachment: MediaAttachment {
                    local_path: Some(file.local_path),
                    thumb_path: file.thumb_path,
                    download_state: MediaDownloadState::Ready,
                    ..item.attachment.clone()
                },
                ..item
            };
            self.with_store(move |store| store.remember_sticker(&downloaded))
                .await?;
        }
        self.emit_stickers().await.map(drop)
    }
}

#[cfg(test)]
mod forward_download_tests {
    use super::*;

    #[test]
    fn received_event_sources_are_rejected_before_payload_lookup() {
        use crate::model::{ReceivedEventCard, ReceivedEventSchedule};

        let source = UiMessage {
            id: Arc::from("fake-forward-source"),
            chat_id: ChatId::from("15550100201@s.whatsapp.net"),
            sender_jid: Arc::from("15550100201@s.whatsapp.net"),
            sender_name: Arc::from("Fixture only"),
            sender_color_idx: 0,
            from_me: false,
            timestamp: 1_700_000_000,
            content: MessageContent::Text("Normal fake content".into()),
            receipt: ReceiptStatus::Delivered,
            is_edited: false,
            is_starred: false,
            is_forwarded: false,
            quoted: None,
            reactions: Vec::new(),
        };
        assert!(reject_read_only_event_sources(std::slice::from_ref(&source)).is_ok());

        for schedule in [
            Some(ReceivedEventSchedule {
                name: "Fixture".into(),
                start_ts: 1_797_780_600,
                end_ts: None,
            }),
            None,
        ] {
            let event = UiMessage {
                content: MessageContent::ReceivedEvent(Box::new(ReceivedEventCard {
                    label: "Event: Fixture".into(),
                    schedule,
                })),
                ..source.clone()
            };
            assert!(matches!(
                reject_read_only_event_sources(&[source.clone(), event]),
                Err(AppError::Send(_))
            ));
        }
    }

    #[tokio::test]
    async fn received_event_unavailable_start_is_denied_by_the_offline_actor() {
        use crate::backend::audio_devices::{AudioRouter, fake::FakeCatalog};
        use crate::backend::media_cache::MediaCache;
        use crate::backend::store::{
            ExtractedProtoAction, ProtoMessageMeta, UiCacheStore, extract_proto_message,
        };
        use crate::model::{AppConfig, DemoMode, ThemeMode};
        use waproto::protobuf::MessageField;

        let dir = crate::backend::test_support::temp_dir("received-event-offline-actor");
        let store = UiCacheStore::open_in_memory().unwrap();
        let chat_id = ChatId::from("15550000941@s.whatsapp.net");
        let mut raw = wa::Message::default();
        let mut event = wa::message::EventMessage::default();
        event.name = Some("Fictional event without start".into());
        raw.event_message = MessageField::some(event);
        let extracted = extract_proto_message(
            ProtoMessageMeta {
                chat_id: chat_id.clone(),
                message_id: Arc::from("fake-event-offline-actor"),
                sender_jid: Arc::from(chat_id.as_str()),
                sender_name: Arc::from("Fixture sender"),
                from_me: false,
                timestamp: 1_700_000_000,
                receipt: ReceiptStatus::Delivered,
                is_starred: false,
            },
            &raw,
        );
        let ExtractedProtoAction::Message(message) = extracted else {
            panic!("synthetic message not extracted");
        };
        assert!(
            matches!(&message.content, MessageContent::ReceivedEvent(card)
            if card.schedule.is_none())
        );
        store
            .upsert_message_with_cached_media(&message, false, Some(&raw))
            .unwrap();
        let config = AppConfig {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            demo_mode: DemoMode::DemoChats,
            initial_theme: ThemeMode::Dark,
            phone_pair: None,
        };
        let media = MediaCache::new(&config.data_dir).unwrap();
        let (evt_tx, events) = async_channel::bounded(1);
        let (sdk_evt_tx, _sdk_events) = async_channel::bounded(1);
        let ctx = BridgeContext::new(
            config,
            AudioRouter::new(Arc::new(FakeCatalog::new(&[], &[]))),
            store,
            media,
            evt_tx,
            sdk_evt_tx,
        );
        assert!(
            ctx.client.is_none(),
            "no connected account in the actor fixture"
        );
        let targets = vec![ChatId::from("15550000942@s.whatsapp.net")];
        let mut plain = (*message).clone();
        plain.id = Arc::from("fake-normal-offline-actor");
        plain.content = MessageContent::Text("Fictional plain text".into());
        assert!(matches!(
            ctx.forward(vec![plain.clone()], targets.clone()).await,
            Err(AppError::Backend(ref reason)) if reason == "Not connected"
        ));
        assert!(matches!(
            ctx.forward(vec![plain, *message], targets).await,
            Err(AppError::Send(ref reason)) if reason == "This message can't be forwarded"
        ));
        assert!(events.is_empty(), "a denied batch emits no backend event");
    }

    #[test]
    fn forwarded_media_does_not_inherit_an_in_flight_download() {
        let attachment = MediaAttachment {
            kind: MediaKind::Document,
            mime_type: "application/pdf".to_string(),
            file_name: Some("sample.pdf".to_string()),
            file_size_bytes: Some(42),
            duration_secs: None,
            width: None,
            height: None,
            waveform: Vec::new(),
            local_path: None,
            thumb_path: None,
            thumbnail: None,
            download_state: MediaDownloadState::Downloading,
            direct_path: Some("/sample".to_string()),
            media_key: Some(vec![1; 32]),
            file_sha256: Some(vec![2; 32]),
            file_enc_sha256: Some(vec![3; 32]),
        };
        let source = MessageContent::Media {
            attachment: Box::new(attachment.clone()),
            caption: Some("Sample".to_string()),
        };

        let mut expected = attachment;
        expected.download_state = MediaDownloadState::RemoteAvailable;
        assert!(matches!(
            forwarded_content(&source),
            MessageContent::Media { attachment, caption }
                if *attachment == expected && caption.as_deref() == Some("Sample")
        ));
        assert!(matches!(
            &source,
            MessageContent::Media { attachment, .. }
                if attachment.download_state == MediaDownloadState::Downloading
        ));

        expected.download_state = MediaDownloadState::Ready;
        expected.local_path = Some(PathBuf::from("/existing/sample.pdf"));
        let source = MessageContent::Media {
            attachment: Box::new(expected.clone()),
            caption: None,
        };
        assert!(matches!(
            forwarded_content(&source),
            MessageContent::Media { attachment, .. } if *attachment == expected
        ));
    }
}
