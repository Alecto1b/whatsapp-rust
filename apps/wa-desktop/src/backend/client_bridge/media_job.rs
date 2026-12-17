use super::BridgeContext;
use super::dispatch::{off_thread, parse_jid, send_failed, send_options};
use super::media_album::AlbumRules;
use super::media_send::{self, LocalMedia, MediaMeta, OutboundMedia};
use super::send::uploaded_attachment;
use crate::backend::store::{AudienceMember, UiCacheStore};
use crate::model::{
    AppError, BackendEvent, ChatId, MediaAttachment, MediaKind, MediaQuality, MessageContent,
    ReceiptStatus, SendAs, UiMessage, avatar_color_index_for, is_optimistic_id,
};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use wacore::proto_helpers::wrap_as_album_child;
use wacore_binary::Jid;
use waproto::whatsapp as wa;
use whatsapp_rust::download::MediaType;
use whatsapp_rust::upload::UploadResponse;
use whatsapp_rust::{Client, MessageId, SendOptions, SendRequest, UploadOptions};

pub(super) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(super) type BuildMessage =
    Box<dyn FnOnce(UploadResponse) -> (wa::Message, MediaAttachment) + Send>;

pub(super) struct SentMedia {
    pub message: Arc<wa::Message>,
    pub attachment: MediaAttachment,
    pub audience: Vec<AudienceMember>,
}

/// The upload and the send stay behind one call because the SDK's upload and
/// send results cannot be built outside it, so a fake replaces both at once.
pub(super) trait MediaUploader: Send + Sync {
    fn new_message_id(&self) -> Arc<str>;

    /// `album` names the album parent the sent message joins.
    fn upload_and_send(
        &self,
        to: Jid,
        options: SendOptions,
        upload: (Vec<u8>, MediaType),
        build: BuildMessage,
        album: Option<wa::MessageKey>,
    ) -> BoxFuture<'_, Result<SentMedia, AppError>>;

    fn album_rules(&self) -> BoxFuture<'_, AlbumRules>;

    fn send_message(
        &self,
        to: Jid,
        options: SendOptions,
        message: wa::Message,
    ) -> BoxFuture<'_, Result<(), AppError>>;
}

impl MediaUploader for Client {
    fn new_message_id(&self) -> Arc<str> {
        Arc::from(self.generate_message_id().as_str())
    }

    fn upload_and_send(
        &self,
        to: Jid,
        options: SendOptions,
        (bytes, media_type): (Vec<u8>, MediaType),
        build: BuildMessage,
        album: Option<wa::MessageKey>,
    ) -> BoxFuture<'_, Result<SentMedia, AppError>> {
        Box::pin(async move {
            let upload = self
                .upload(bytes, media_type, UploadOptions::default())
                .await
                .map_err(|err| AppError::Media(format!("upload failed: {err}")))?;
            let (message, attachment) = build(upload);
            let message = match album {
                Some(parent) => wrap_as_album_child(message, parent),
                None => message,
            };
            let request = SendRequest::new(&to, message).with_options(options);
            let sent = self.send(request).await.map_err(send_failed)?;
            Ok(SentMedia {
                audience: AudienceMember::of_send(sent.group_audience.as_deref()),
                message: sent.message,
                attachment,
            })
        })
    }

    fn album_rules(&self) -> BoxFuture<'_, AlbumRules> {
        Box::pin(AlbumRules::read(self))
    }

    fn send_message(
        &self,
        to: Jid,
        options: SendOptions,
        message: wa::Message,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            let request = SendRequest::new(&to, message).with_options(options);
            self.send(request).await.map(|_| ()).map_err(send_failed)
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct MediaSendJob {
    pub chat_id: ChatId,
    pub temp_id: Arc<str>,
    pub path: PathBuf,
    pub caption: Option<String>,
    pub send_as: SendAs,
    pub quality: MediaQuality,
    pub view_once: bool,
    pub album: Option<wa::MessageKey>,
}

#[derive(Clone)]
pub(super) struct MediaSendDeps {
    pub uploader: Arc<dyn MediaUploader>,
    pub store: UiCacheStore,
    pub evt_tx: async_channel::Sender<BackendEvent>,
    pub own_jid: Arc<str>,
}

impl MediaSendDeps {
    fn emit(&self, event: BackendEvent) {
        if let Err(err) = self.evt_tx.try_send(event) {
            log::warn!("backend event queue full/closed: {err}");
        }
    }
}

impl BridgeContext {
    pub(super) fn start_media_send(&mut self, job: MediaSendJob) {
        let Some(deps) = self.media_send_deps() else {
            self.emit(BackendEvent::MessageSendFailed {
                chat_id: job.chat_id,
                temp_id: job.temp_id,
                error: "Not connected".to_string(),
            });
            return;
        };
        self.spawn_media_send(job, deps);
    }

    pub(super) fn media_send_deps(&self) -> Option<MediaSendDeps> {
        let client = self.client.clone()?;
        Some(MediaSendDeps {
            own_jid: Arc::from(self.own_jid_string().unwrap_or_else(|| "me".to_string())),
            uploader: client,
            store: self.store.clone(),
            evt_tx: self.evt_tx.clone(),
        })
    }

    pub(super) fn spawn_media_send(&mut self, job: MediaSendJob, deps: MediaSendDeps) {
        while self.media_sends.try_join_next().is_some() {}
        self.media_sends.spawn(send_media_job(job, deps));
    }
}

/// The message id is fixed before the upload starts and the bubble takes it
/// at once, so a receipt that races the end of the send still finds its row.
/// A retry keeps the id of the attempt that never reached the server.
pub(super) async fn send_media_job(job: MediaSendJob, deps: MediaSendDeps) {
    let message_id = if is_optimistic_id(&job.temp_id) {
        deps.uploader.new_message_id()
    } else {
        Arc::clone(&job.temp_id)
    };
    let Err((err, shown_as)) = deliver(&job, &deps, message_id).await else {
        return;
    };
    let store = deps.store.clone();
    let (chat_id, id) = (job.chat_id.clone(), Arc::clone(&shown_as));
    if let Err(store_err) =
        off_thread(move || store.update_receipt(&chat_id, &id, ReceiptStatus::Failed)).await
    {
        log::warn!("mark media send failed: {store_err}");
    }
    deps.emit(BackendEvent::MessageSendFailed {
        chat_id: job.chat_id,
        temp_id: shown_as,
        error: err.to_string(),
    });
}

async fn deliver(
    job: &MediaSendJob,
    deps: &MediaSendDeps,
    message_id: Arc<str>,
) -> Result<(), (AppError, Arc<str>)> {
    let before_rename = |err| (err, Arc::clone(&job.temp_id));
    let jid = parse_jid(&job.chat_id).map_err(before_rename)?;
    let (path, send_as, quality) = (job.path.clone(), job.send_as, job.quality);
    let LocalMedia {
        kind,
        media_type,
        mime_type,
        bytes,
        meta,
    } = off_thread(move || media_send::read_local(&path, send_as, quality))
        .await
        .map_err(before_rename)?;

    let timestamp = wacore::time::now_secs();
    let pending = own_message(
        job,
        deps,
        (Arc::clone(&message_id), timestamp),
        MediaAttachment {
            view_once: job.view_once,
            ..meta.describe(media_send::local_attachment(
                &job.path,
                job.send_as,
                Some(bytes.len() as u64),
            ))
        },
        ReceiptStatus::Pending,
    );
    let store = deps.store.clone();
    let stored = pending.clone();
    let summary = off_thread(move || store.upsert_sent_message(&stored))
        .await
        .map_err(before_rename)?;
    if job.temp_id != message_id {
        deps.emit(BackendEvent::MessageSentConfirmed {
            chat_id: job.chat_id.clone(),
            temp_id: Arc::clone(&job.temp_id),
            server_id: Arc::clone(&message_id),
            receipt: ReceiptStatus::Pending,
        });
    }
    deps.emit(BackendEvent::MessageUpserted(Box::new(pending)));
    deps.emit(BackendEvent::ChatUpserted(Box::new(summary)));

    let options = send_options(&deps.store, &job.chat_id)
        .await
        .with_message_id(
            MessageId::try_from(message_id.as_ref())
                .map_err(|err| (send_failed(err), Arc::clone(&message_id)))?,
        );
    let sent = deps
        .uploader
        .upload_and_send(
            jid,
            options,
            (bytes, media_type),
            outbound_builder(job, kind, mime_type, meta),
            job.album.clone(),
        )
        .await
        .map_err(|err| (err, Arc::clone(&message_id)))?;

    let mut message = own_message(
        job,
        deps,
        (message_id, timestamp),
        sent.attachment,
        ReceiptStatus::Sent,
    );
    message.receipt = record_sent(deps, message.clone(), sent.message, sent.audience).await;
    deps.emit(BackendEvent::OutgoingMessageSent {
        owner: Arc::clone(&deps.own_jid),
    });
    deps.emit(BackendEvent::MessageUpserted(Box::new(message)));
    Ok(())
}

/// The server has the message by now, so a cache write that fails is only
/// logged: reporting it as a failed send would offer a Retry that sends twice.
async fn record_sent(
    deps: &MediaSendDeps,
    mut message: UiMessage,
    payload: Arc<wa::Message>,
    audience: Vec<AudienceMember>,
) -> ReceiptStatus {
    let store = deps.store.clone();
    let saved = off_thread(move || {
        let (chat, id) = (&message.chat_id, &message.id);
        store.update_receipt(chat, id, message.receipt)?;
        store.save_payload(chat, id, &payload)?;
        store.save_audience(chat, id, &audience)?;
        // Receipts received during the upload can now be counted against the audience.
        if chat.is_group()
            && let Some(receipt) = store.group_ticks(chat, id)?
            && receipt != message.receipt
        {
            store.update_receipt(chat, id, receipt)?;
            message.receipt = receipt;
        }
        Ok((store.upsert_message(&message, false)?, message.receipt))
    })
    .await;
    match saved {
        Ok((summary, receipt)) => {
            deps.emit(BackendEvent::ChatUpserted(Box::new(summary)));
            receipt
        }
        Err(err) => {
            log::warn!("record sent media: {err}");
            ReceiptStatus::Sent
        }
    }
}

fn outbound_builder(
    job: &MediaSendJob,
    kind: MediaKind,
    mime_type: String,
    meta: MediaMeta,
) -> BuildMessage {
    let (path, caption, view_once) = (job.path.clone(), job.caption.clone(), job.view_once);
    Box::new(move |upload| {
        let attachment = MediaAttachment {
            view_once,
            ..meta.describe(uploaded_attachment(kind, &mime_type, &upload, path))
        };
        let file_name = attachment
            .file_name
            .clone()
            .unwrap_or_else(|| "attachment".to_string());
        let proto = OutboundMedia::new(kind, &mime_type, &file_name, caption.as_deref(), &meta)
            .into_message(upload);
        let proto = if view_once {
            media_send::as_view_once(proto)
        } else {
            proto
        };
        (proto, attachment)
    })
}

fn own_message(
    job: &MediaSendJob,
    deps: &MediaSendDeps,
    (id, timestamp): (Arc<str>, i64),
    attachment: MediaAttachment,
    receipt: ReceiptStatus,
) -> UiMessage {
    UiMessage {
        id,
        chat_id: job.chat_id.clone(),
        sender_jid: Arc::clone(&deps.own_jid),
        sender_name: Arc::from("You"),
        sender_color_idx: avatar_color_index_for(&deps.own_jid),
        from_me: true,
        timestamp,
        content: MessageContent::Media {
            attachment: Box::new(MediaAttachment {
                album_parent: job
                    .album
                    .as_ref()
                    .and_then(|parent| parent.id.as_deref())
                    .map(Arc::from),
                ..attachment
            }),
            caption: job.caption.clone(),
        },
        receipt,
        is_edited: false,
        is_starred: false,
        is_forwarded: false,
        quoted: None,
        reactions: Vec::new(),
    }
}
